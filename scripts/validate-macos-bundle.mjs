import { execFileSync, spawnSync } from "node:child_process";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  rmSync,
  statSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { isAllowedMachORpath, parseMachORpaths } from "./package-native-macos.mjs";

const REPO_ROOT = resolve(fileURLToPath(new URL("..", import.meta.url)));
const EXPECTED_BUNDLE_IDENTIFIER = "com.henjicc.sayit";

function latestDiskImage(dmgDirectory) {
  if (!existsSync(dmgDirectory)) return null;
  return (
    readdirSync(dmgDirectory)
      .filter((name) => name.endsWith(".dmg"))
      .map((name) => resolve(dmgDirectory, name))
      .sort((left, right) => statSync(right).mtimeMs - statSync(left).mtimeMs)[0] || null
  );
}

/** 解析 `validate-macos-bundle.mjs` 命令行参数。 */
export function parseValidateMacBundleArgs(argv = []) {
  let native = false;
  let targetPath = null;

  for (const arg of argv) {
    if (arg === "--native") {
      native = true;
    } else if (arg.startsWith("-")) {
      throw new Error(`未知参数：${arg}`);
    } else if (targetPath === null) {
      targetPath = arg;
    } else {
      throw new Error(`多余的路径参数：${arg}`);
    }
  }

  return { native, targetPath };
}

/** 无参时优先探测 `native/target/release/bundle/`，不存在再回退 `src-tauri/target/release/bundle/`。 */
export function resolveDefaultBundleTarget({ repoRoot = REPO_ROOT, productName } = {}) {
  const resolvedProductName =
    productName || JSON.parse(readFileSync(resolve(repoRoot, "src-tauri/tauri.conf.json"), "utf8")).productName;
  const nativeAppPath = resolve(repoRoot, `native/target/release/bundle/macos/${resolvedProductName}.app`);
  const nativeDmgDir = resolve(repoRoot, "native/target/release/bundle/dmg");
  const tauriAppPath = resolve(repoRoot, `src-tauri/target/release/bundle/macos/${resolvedProductName}.app`);
  const tauriDmgDir = resolve(repoRoot, "src-tauri/target/release/bundle/dmg");

  if (existsSync(nativeAppPath)) return nativeAppPath;
  const nativeDmg = latestDiskImage(nativeDmgDir);
  if (nativeDmg) return nativeDmg;
  if (existsSync(tauriAppPath)) return tauriAppPath;
  const tauriDmg = latestDiskImage(tauriDmgDir);
  if (tauriDmg) return tauriDmg;
  return nativeAppPath;
}

/** 判断目标路径是否位于 `native/target/` 输出目录下。 */
export function isUnderNativeTarget(targetPath, repoRoot = REPO_ROOT) {
  if (!targetPath) return false;
  const nativeTarget = resolve(repoRoot, "native/target");
  const rel = relative(nativeTarget, resolve(targetPath));
  return rel !== "" && !rel.startsWith("..") && !isAbsolute(rel);
}

/** 判断本次校验是否应启用原生应用包强制门禁（`--native`、原生输出目录或包内含 `nsh/app.json`）。 */
export function shouldValidateAsNative({
  targetPath = null,
  appPath = null,
  forceNative = false,
  repoRoot = REPO_ROOT,
} = {}) {
  if (forceNative) return true;
  if (targetPath && isUnderNativeTarget(targetPath, repoRoot)) return true;
  if (appPath && existsSync(resolve(appPath, "Contents/Resources/nsh/app.json"))) return true;
  return false;
}

/** 校验原生 macOS 应用包的专属防退化约束：`nsh/app.json`、`sayit-mcp` 可执行、禁止 `sayit-sdk`。 */
export function validateNativeBundleRequirements(appPath) {
  const nshAppJsonPath = resolve(appPath, "Contents/Resources/nsh/app.json");
  if (!existsSync(nshAppJsonPath) || !statSync(nshAppJsonPath).isFile()) {
    throw new Error(`macOS 原生应用包缺少身份配置 Contents/Resources/nsh/app.json：${nshAppJsonPath}`);
  }
  let nshAppJson;
  try {
    nshAppJson = JSON.parse(readFileSync(nshAppJsonPath, "utf8"));
  } catch (error) {
    throw new Error(`macOS 原生应用包 Contents/Resources/nsh/app.json 不是有效 JSON：${error.message}`);
  }
  if (!nshAppJson || typeof nshAppJson !== "object" || Array.isArray(nshAppJson)) {
    throw new Error(`macOS 原生应用包 Contents/Resources/nsh/app.json 必须是 JSON 对象：${nshAppJsonPath}`);
  }
  if (nshAppJson.id !== EXPECTED_BUNDLE_IDENTIFIER) {
    throw new Error(
      `macOS 原生应用包 nsh/app.json 的 id 必须为 ${EXPECTED_BUNDLE_IDENTIFIER}，实际为：${String(nshAppJson.id ?? "(空)")}`,
    );
  }
  if (typeof nshAppJson.name !== "string" || !nshAppJson.name.trim()) {
    throw new Error(`macOS 原生应用包 nsh/app.json 缺少非空 name 字段：${nshAppJsonPath}`);
  }

  const mcpBinaryPath = resolve(appPath, "Contents/MacOS/sayit-mcp");
  if (!existsSync(mcpBinaryPath) || !statSync(mcpBinaryPath).isFile()) {
    throw new Error(`macOS 原生应用包缺少 MCP 桥接程序：${mcpBinaryPath}`);
  }
  if (process.platform !== "win32" && (statSync(mcpBinaryPath).mode & 0o111) === 0) {
    throw new Error(`macOS 原生应用包中的 sayit-mcp 缺少可执行权限：${mcpBinaryPath}`);
  }

  const forbiddenSdkPath = resolve(appPath, "Contents/MacOS/sayit-sdk");
  let sdkExists = false;
  try {
    lstatSync(forbiddenSdkPath);
    sdkExists = true;
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
  }
  if (sdkExists) {
    throw new Error(`macOS 原生应用包禁止包含已废弃的 sayit-sdk：${forbiddenSdkPath}`);
  }
}

function command(commandPath, args) {
  return execFileSync(commandPath, args, { encoding: "utf8" }).trim();
}

function codeSigningIdentifier(binary) {
  const result = spawnSync("/usr/bin/codesign", ["-d", "--verbose=4", binary], {
    encoding: "utf8",
  });
  if (result.error) throw result.error;
  const output = `${result.stdout || ""}\n${result.stderr || ""}`;
  const identifier = output.match(/^Identifier=(.+)$/m)?.[1]?.trim();
  if (result.status !== 0 || !identifier) {
    throw new Error(`无法读取代码签名标识：${binary}\n${output.trim()}`);
  }
  return identifier;
}

function filesUnder(path) {
  const entries = [];
  for (const name of readdirSync(path)) {
    const child = resolve(path, name);
    const stat = lstatSync(child);
    if (stat.isDirectory()) entries.push(...filesUnder(child));
    else if (stat.isFile()) entries.push(child);
  }
  return entries;
}

function versionParts(value) {
  if (!/^\d+(?:\.\d+){0,2}$/.test(value)) {
    throw new Error(`无法解析 macOS 版本：${value}`);
  }
  return value.split(".").map(Number);
}

function compareVersions(left, right) {
  const a = versionParts(left);
  const b = versionParts(right);
  for (let index = 0; index < Math.max(a.length, b.length); index += 1) {
    const difference = (a[index] || 0) - (b[index] || 0);
    if (difference !== 0) return Math.sign(difference);
  }
  return 0;
}

function minimumVersions(binary, loadCommandsOutput = command("/usr/bin/otool", ["-l", binary])) {
  const versions = [];
  const lines = loadCommandsOutput.split("\n");
  for (let index = 0; index < lines.length; index += 1) {
    const loadCommand = lines[index].trim();
    if (loadCommand !== "cmd LC_BUILD_VERSION" && loadCommand !== "cmd LC_VERSION_MIN_MACOSX") {
      continue;
    }
    const valueLabel = loadCommand === "cmd LC_BUILD_VERSION" ? "minos" : "version";
    for (let cursor = index + 1; cursor < Math.min(lines.length, index + 12); cursor += 1) {
      const match = lines[cursor].trim().match(new RegExp(`^${valueLabel}\\s+(\\S+)`));
      if (match) {
        versions.push(match[1]);
        break;
      }
    }
  }
  if (versions.length === 0) {
    throw new Error(`Mach-O 缺少最低系统版本：${binary}`);
  }
  return versions;
}

function architectures(binary) {
  const values = command("/usr/bin/lipo", ["-archs", binary]).split(/\s+/).filter(Boolean);
  if (values.length === 0) {
    throw new Error(`Mach-O 缺少可识别的处理器架构：${binary}`);
  }
  return values;
}

function dynamicDependencies(binary) {
  return command("/usr/bin/otool", ["-L", binary])
    .split("\n")
    .slice(1)
    .map((line) => line.trim().split(/\s+/, 1)[0])
    .filter(Boolean);
}

function validateDependency(appPath, executablePath, binary, dependency) {
  let bundledPath = null;
  if (dependency.startsWith("@rpath/")) {
    bundledPath = resolve(appPath, "Contents/Frameworks", dependency.slice("@rpath/".length));
  } else if (dependency.startsWith("@loader_path/")) {
    bundledPath = resolve(binary, "..", dependency.slice("@loader_path/".length));
  } else if (dependency.startsWith("@executable_path/")) {
    bundledPath = resolve(executablePath, "..", dependency.slice("@executable_path/".length));
  } else if (
    dependency.startsWith("/") &&
    !dependency.startsWith("/System/Library/") &&
    !dependency.startsWith("/usr/lib/")
  ) {
    throw new Error(`Mach-O 依赖了应用包外的绝对路径：${binary} -> ${dependency}`);
  }

  if (bundledPath && !existsSync(bundledPath)) {
    throw new Error(`Mach-O 依赖未随应用打包：${binary} -> ${dependency}`);
  }
}

export function validateApp(appPath, { native = false } = {}) {
  const verify = spawnSync("/usr/bin/codesign", ["--verify", "--deep", "--strict", appPath], {
    encoding: "utf8",
  });
  if (verify.error) throw verify.error;
  if (verify.status !== 0) {
    const detail = `${verify.stdout || ""}\n${verify.stderr || ""}`.trim();
    throw new Error(`macOS 应用包代码签名校验失败：${appPath}\n${detail}`);
  }
  if (native) {
    validateNativeBundleRequirements(appPath);
  }
  const infoPlist = resolve(appPath, "Contents/Info.plist");
  const assetsCar = resolve(appPath, "Contents/Resources/Assets.car");
  const iconNameResult = spawnSync(
    "/usr/bin/plutil",
    ["-extract", "CFBundleIconName", "raw", "-o", "-", infoPlist],
    { encoding: "utf8" },
  );
  const iconName = iconNameResult.status === 0 ? iconNameResult.stdout.trim() : "";
  const hasAssetsCar = existsSync(assetsCar) && statSync(assetsCar).size > 0;
  if (process.env.CI) {
    if (!hasAssetsCar) {
      throw new Error(`CI 发布包缺少 macOS Liquid Glass 图标资源：${assetsCar}`);
    }
    if (iconName !== "AppIcon") {
      throw new Error(`CI 发布包缺少或错误的 CFBundleIconName：${iconName || "(未设置)"}`);
    }
  } else if (hasAssetsCar !== (iconName === "AppIcon")) {
    throw new Error(
      `macOS 图标配置不一致：Assets.car=${hasAssetsCar ? "存在" : "缺失"}，CFBundleIconName=${iconName || "(未设置)"}`,
    );
  }
  const declaredMinimum = command("/usr/bin/plutil", [
    "-extract",
    "LSMinimumSystemVersion",
    "raw",
    "-o",
    "-",
    infoPlist,
  ]);
  const executableName = command("/usr/bin/plutil", [
    "-extract",
    "CFBundleExecutable",
    "raw",
    "-o",
    "-",
    infoPlist,
  ]);
  const executablePath = resolve(appPath, "Contents/MacOS", executableName);
  if (!existsSync(executablePath)) {
    throw new Error(`macOS 应用包缺少主程序：${executablePath}`);
  }
  const appleSpeechHelper = resolve(appPath, "Contents/MacOS/sayit-apple-speech");
  if (!existsSync(appleSpeechHelper)) {
    throw new Error(`macOS 应用包缺少 Apple 语音识别助手：${appleSpeechHelper}`);
  }
  let speechCheck;
  try {
    const speechCheckLine = command(appleSpeechHelper, ["--self-check"])
      .split("\n")
      .filter(Boolean)
      .at(-1);
    speechCheck = JSON.parse(speechCheckLine || "{}");
  } catch (error) {
    throw new Error(`Apple 语音识别助手自检失败：${error.message}`);
  }
  if (
    speechCheck.identityValid !== true ||
    speechCheck.bundleIdentifier !== EXPECTED_BUNDLE_IDENTIFIER ||
    speechCheck.usageDescriptionPresent !== true
  ) {
    throw new Error(`Apple 语音识别助手缺少稳定的权限身份：${JSON.stringify(speechCheck)}`);
  }
  if (codeSigningIdentifier(appleSpeechHelper) !== EXPECTED_BUNDLE_IDENTIFIER) {
    throw new Error("Apple 语音识别助手代码签名没有复用主应用身份");
  }
  const llmEngine = resolve(appPath, "Contents/MacOS/sayit-llm");
  if (!existsSync(llmEngine)) {
    throw new Error(`macOS 应用包缺少本地整理模型推理程序：${llmEngine}`);
  }
  const binaries = filesUnder(resolve(appPath, "Contents")).filter((path) =>
    command("/usr/bin/file", ["--brief", path]).includes("Mach-O"),
  );
  if (binaries.length === 0) {
    throw new Error(`macOS 应用包内没有 Mach-O：${appPath}`);
  }

  const mainArchitectures = architectures(executablePath);
  const expectedArchitecture = process.env.EXPECTED_ARCH?.trim() || "arm64";
  if (mainArchitectures.length !== 1 || mainArchitectures[0] !== expectedArchitecture) {
    throw new Error(
      `主程序架构应为 ${expectedArchitecture}，实际为 ${mainArchitectures.join(" ")}：${executablePath}`,
    );
  }

  for (const binary of binaries) {
    const binaryArchitectures = architectures(binary);
    for (const architecture of mainArchitectures) {
      if (!binaryArchitectures.includes(architecture)) {
        throw new Error(
          `Mach-O 缺少主程序所需架构 ${architecture}：${binary}（实际 ${binaryArchitectures.join(" ")}）`,
        );
      }
    }
    const loadCommandsOutput = command("/usr/bin/otool", ["-l", binary]);
    for (const minimum of minimumVersions(binary, loadCommandsOutput)) {
      if (compareVersions(minimum, declaredMinimum) > 0) {
        throw new Error(
          `应用声明最低 macOS ${declaredMinimum}，但 ${binary} 要求 macOS ${minimum}`,
        );
      }
    }
    if (native) {
      for (const rpath of parseMachORpaths(loadCommandsOutput)) {
        if (!isAllowedMachORpath(rpath)) {
          throw new Error(`Mach-O 包含未清理的外部 rpath：${binary} -> ${rpath}`);
        }
      }
    }
    for (const dependency of dynamicDependencies(binary)) {
      validateDependency(appPath, executablePath, binary, dependency);
    }
  }

  console.log(
    `macOS 应用包校验通过（${native ? "native" : "webview"}）：声明最低版本 ${declaredMinimum}，主程序架构 ${mainArchitectures.join(" ")}，检查 ${binaries.length} 个 Mach-O。`,
  );
}

function main() {
  const { productName } = JSON.parse(
    readFileSync(resolve(REPO_ROOT, "src-tauri/tauri.conf.json"), "utf8"),
  );
  const options = parseValidateMacBundleArgs(process.argv.slice(2));
  const requestedPath = options.targetPath
    ? resolve(options.targetPath)
    : resolveDefaultBundleTarget({ repoRoot: REPO_ROOT, productName });

  if (!existsSync(requestedPath)) {
    throw new Error(`macOS 应用包或磁盘映像不存在：${requestedPath}`);
  }

  if (requestedPath.endsWith(".dmg")) {
    const temporaryDirectory = mkdtempSync(join(tmpdir(), "sayit-dmg-validation-"));
    const mountPath = resolve(temporaryDirectory, "mounted");
    mkdirSync(mountPath);
    let attached = false;
    try {
      execFileSync(
        "/usr/bin/hdiutil",
        ["attach", requestedPath, "-readonly", "-nobrowse", "-mountpoint", mountPath],
        { stdio: "ignore" },
      );
      attached = true;
      const apps = readdirSync(mountPath).filter((name) => name.endsWith(".app"));
      const expectedAppName = `${productName}.app`;
      if (apps.length !== 1 || apps[0] !== expectedAppName) {
        throw new Error(
          `macOS 磁盘映像应包含唯一应用包 ${expectedAppName}，实际为 [${apps.join(", ")}]：${requestedPath}`,
        );
      }
      const applicationsLink = resolve(mountPath, "Applications");
      if (
        !existsSync(applicationsLink) ||
        !lstatSync(applicationsLink).isSymbolicLink() ||
        readlinkSync(applicationsLink) !== "/Applications"
      ) {
        throw new Error(`macOS 磁盘映像缺少指向 /Applications 的替身：${requestedPath}`);
      }
      if (!existsSync(resolve(mountPath, ".DS_Store"))) {
        throw new Error(`macOS 磁盘映像缺少自定义窗口布局 (.DS_Store)：${requestedPath}`);
      }
      if (!existsSync(resolve(mountPath, ".background.tiff"))) {
        throw new Error(`macOS 磁盘映像缺少 Retina 安装背景图 (.background.tiff)：${requestedPath}`);
      }
      const mountedAppPath = resolve(mountPath, apps[0]);
      validateApp(mountedAppPath, {
        native: shouldValidateAsNative({
          targetPath: requestedPath,
          appPath: mountedAppPath,
          forceNative: options.native,
          repoRoot: REPO_ROOT,
        }),
      });
    } finally {
      try {
        if (attached) {
          execFileSync("/usr/bin/hdiutil", ["detach", mountPath], { stdio: "ignore" });
        }
      } finally {
        rmSync(temporaryDirectory, { recursive: true, force: true });
      }
    }
  } else {
    validateApp(requestedPath, {
      native: shouldValidateAsNative({
        targetPath: requestedPath,
        appPath: requestedPath,
        forceNative: options.native,
        repoRoot: REPO_ROOT,
      }),
    });
  }
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href;

if (isEntrypoint) {
  main();
}
