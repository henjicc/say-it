import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { injectMacosLiquidGlassIcon } from "./build-macos-icon.mjs";
import { spawnCargo } from "./cargo-exec.mjs";
import { withMacBuildEnv } from "./macos-build-env.mjs";
import {
  readSigningP12Env,
  signAppBundleWithP12,
  signLocalAppBundle,
} from "./macos-dev-signing.mjs";
import { repairIncompleteSherpaCache } from "./rust-cache-guard.mjs";

const REPO_ROOT = path.resolve(fileURLToPath(new URL("..", import.meta.url)));

export const MAC_BUNDLE_IDENTIFIER = "com.henjicc.sayit";
export const MAC_MINIMUM_SYSTEM_VERSION = "15.5";

export const MAC_REQUIRED_BINARIES = Object.freeze([
  "Contents/MacOS/SayIt",
  "Contents/MacOS/sayit-mcp",
  "Contents/MacOS/sayit-llm",
  "Contents/MacOS/sayit-apple-speech",
]);

export const MAC_REQUIRED_FRAMEWORKS = Object.freeze([
  "Contents/Frameworks/libsherpa-onnx-c-api.dylib",
  "Contents/Frameworks/libonnxruntime.dylib",
]);

export const MAC_REQUIRED_RESOURCES = Object.freeze([
  "Contents/Resources/icon.icns",
  "Contents/Resources/nsh/app.json",
]);

/**
 * 生成 `Contents/Resources/nsh/app.json`，供 `nsh-macos-app` 启动时读取正式产品身份
 * （菜单栏标题、日志与数据目录），避免缺失时退化为默认 `"nsh"` / `"com.longbridge.nsh.host"`。
 */
export function buildMacNshAppJson({
  id = MAC_BUNDLE_IDENTIFIER,
  name = "说吧!",
  version = null,
} = {}) {
  const normalizedId = String(id ?? "").trim();
  const normalizedName = String(name ?? "").trim();
  if (!normalizedId) throw new Error("生成 nsh/app.json 缺少 id");
  if (!normalizedName) throw new Error("生成 nsh/app.json 缺少 name");
  const payload = {
    id: normalizedId,
    name: normalizedName,
    ...(version && String(version).trim() ? { version: String(version).trim() } : {}),
  };
  return `${JSON.stringify(payload, null, 2)}\n`;
}

export const MAC_FORBIDDEN_FILES = Object.freeze(["sayit-sdk", "sayit-sdk.exe"]);
export const SAYIT_MCP_TAURI_CONFIG = JSON.stringify({
  bundle: {
    active: false,
    externalBin: [],
  },
});

/** 构造独立构建 `sayit-mcp` 的 Cargo 参数与环境：关闭默认 `custom-protocol` 特性并禁用 bundle 检查，避免依赖 `ui/dist`。 */
export function buildSayitMcpCargoSpec(baseEnv = process.env) {
  return {
    args: [
      "build",
      "--release",
      "--locked",
      "--no-default-features",
      "--manifest-path",
      "src-tauri/Cargo.toml",
      "--bin",
      "sayit-mcp",
    ],
    env: {
      ...baseEnv,
      TAURI_CONFIG: SAYIT_MCP_TAURI_CONFIG,
    },
  };
}

export const DEFAULT_MAC_USAGE_DESCRIPTIONS = Object.freeze({
  NSMicrophoneUsageDescription: "说吧!需要使用麦克风进行语音输入、听写和实时字幕。",
  NSSpeechRecognitionUsageDescription:
    "说吧!需要使用 macOS 语音识别能力进行纯本地实时听写，音频不会发送到网络。",
  NSScreenCaptureUsageDescription:
    "说吧!需要捕获系统音频和当前窗口画面，用于实时字幕与本机 OCR 场景感知。",
});

function toPosixRel(relPath) {
  return relPath.replace(/\\/g, "/").replace(/^\/+/, "");
}

function escapeXml(value) {
  return String(value ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&apos;");
}

function unescapeXml(value) {
  return String(value ?? "")
    .replace(/&apos;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&gt;/g, ">")
    .replace(/&lt;/g, "<")
    .replace(/&amp;/g, "&");
}

/** 解析 macOS 原生打包脚本参数。 */
export function parseMacPackageArgs(argv = []) {
  let stageOnly = false;
  let skipBuild = false;
  let requireActool = false;
  let devSign = false;
  let adHoc = false;
  let outputDir = null;
  let appDir = null;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--stage-only") {
      stageOnly = true;
    } else if (arg === "--skip-build") {
      skipBuild = true;
    } else if (arg === "--require-actool") {
      requireActool = true;
    } else if (arg === "--dev-sign") {
      devSign = true;
    } else if (arg === "--ad-hoc") {
      adHoc = true;
    } else if (arg === "--output-dir") {
      outputDir = argv[++i] ?? null;
      if (!outputDir) throw new Error("--output-dir 缺少目录参数");
    } else if (arg.startsWith("--output-dir=")) {
      outputDir = arg.slice("--output-dir=".length) || null;
      if (!outputDir) throw new Error("--output-dir 缺少目录参数");
    } else if (arg === "--app-dir") {
      appDir = argv[++i] ?? null;
      if (!appDir) throw new Error("--app-dir 缺少目录参数");
    } else if (arg.startsWith("--app-dir=")) {
      appDir = arg.slice("--app-dir=".length) || null;
      if (!appDir) throw new Error("--app-dir 缺少目录参数");
    } else {
      throw new Error(`未知参数：${arg}`);
    }
  }

  return { stageOnly, skipBuild, requireActool, devSign, adHoc, outputDir, appDir };
}

/**
 * 决定 macOS 应用包签名模式（全程免费，不依赖 Apple Developer 证书）：
 * 1. 配置了固定自签名 .p12 环境变量（未显式指定 `--ad-hoc` / `--dev-sign`）→ `"p12"`（CI 正式版跨版本保权限）；
 * 2. 本机非 CI 默认（或显式 `--dev-sign`）→ `"dev"`（复用本机开发自签名证书，对齐 `run-tauri.mjs`）；
 * 3. CI 未配置 .p12 或显式 `--ad-hoc` → `"adhoc"`。
 */
export function resolveMacSigningMode({
  devSign = false,
  adHoc = false,
  ci = Boolean(process.env.CI),
  env = process.env,
} = {}) {
  if (devSign && adHoc) {
    throw new Error("--dev-sign 与 --ad-hoc 不能同时使用。");
  }
  if (devSign && ci) {
    throw new Error("CI 构建禁止使用 --dev-sign，请通过固定自签名 .p12 Secret 或 ad-hoc 签名。");
  }
  if (adHoc) {
    return "adhoc";
  }
  if (devSign) {
    return "dev";
  }
  const p12 = readSigningP12Env(env);
  if (p12) {
    return "p12";
  }
  return ci ? "adhoc" : "dev";
}

/** 从 `otool -l` 输出中提取全部 `LC_RPATH` 路径（保留全部原始出现次数，确保重复构建机 rpath 逐条清理）。 */
export function parseMachORpaths(otoolLoadOutput) {
  const rpaths = [];
  const lines = String(otoolLoadOutput ?? "").split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    if (lines[i].trim() !== "cmd LC_RPATH") continue;
    for (let j = i + 1; j < lines.length; j += 1) {
      const trimmed = lines[j].trim();
      if (trimmed.startsWith("Load command ") || trimmed.startsWith("cmd ")) break;
      const match = /^path\s+(.+?)\s+\(offset\s+\d+\)$/.exec(trimmed);
      if (match) {
        const rpath = match[1].trim();
        if (rpath) {
          rpaths.push(rpath);
        }
        break;
      }
    }
  }
  return rpaths;
}

/** 判断 Mach-O 的 `LC_RPATH` 是否允许保留（包内相对路径或 macOS 系统库目录）。 */
export function isAllowedMachORpath(rpath) {
  const value = String(rpath ?? "").trim();
  return (
    value === "@executable_path" ||
    value.startsWith("@executable_path/") ||
    value === "@loader_path" ||
    value.startsWith("@loader_path/") ||
    value === "/usr/lib" ||
    value.startsWith("/usr/lib/") ||
    value.startsWith("/System/Library/")
  );
}

/** 从 `src-tauri/Info.plist` 提取权限声明文案，缺失项回退内置正式文案。 */
export function extractPlistUsageDescriptions(plistXml) {
  const result = { ...DEFAULT_MAC_USAGE_DESCRIPTIONS };
  if (typeof plistXml !== "string" || !plistXml.trim()) return result;
  for (const key of Object.keys(DEFAULT_MAC_USAGE_DESCRIPTIONS)) {
    const re = new RegExp(`<key>${key}</key>\\s*<string>([\\s\\S]*?)</string>`);
    const match = re.exec(plistXml);
    if (match && match[1].trim()) {
      result[key] = unescapeXml(match[1].trim());
    }
  }
  return result;
}

/**
 * 生成 macOS 原生 `.app` 的 `Contents/Info.plist`，与正式版元数据、权限声明和 `.sayit` 扩展包 UTI 保持一致。
 */
export function buildMacInfoPlist({
  version,
  bundleIdentifier = MAC_BUNDLE_IDENTIFIER,
  bundleName = "SayIt",
  displayName = "说吧!",
  executableName = "SayIt",
  minimumSystemVersion = MAC_MINIMUM_SYSTEM_VERSION,
  iconFile = "icon.icns",
  iconName = null,
  usageDescriptions = DEFAULT_MAC_USAGE_DESCRIPTIONS,
}) {
  if (!version) throw new Error("生成 Info.plist 缺少 version");
  const usage = { ...DEFAULT_MAC_USAGE_DESCRIPTIONS, ...usageDescriptions };
  const utiIdentifier = `${bundleIdentifier}.sayit`;

  const lines = [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">',
    '<plist version="1.0">',
    "<dict>",
    "  <key>CFBundleDevelopmentRegion</key>",
    "  <string>zh_CN</string>",
    "  <key>CFBundleDisplayName</key>",
    `  <string>${escapeXml(displayName)}</string>`,
    "  <key>CFBundleExecutable</key>",
    `  <string>${escapeXml(executableName)}</string>`,
    "  <key>CFBundleIconFile</key>",
    `  <string>${escapeXml(iconFile)}</string>`,
    ...(iconName
      ? ["  <key>CFBundleIconName</key>", `  <string>${escapeXml(iconName)}</string>`]
      : []),
    "  <key>CFBundleIdentifier</key>",
    `  <string>${escapeXml(bundleIdentifier)}</string>`,
    "  <key>CFBundleInfoDictionaryVersion</key>",
    "  <string>6.0</string>",
    "  <key>CFBundleName</key>",
    `  <string>${escapeXml(bundleName)}</string>`,
    "  <key>CFBundlePackageType</key>",
    "  <string>APPL</string>",
    "  <key>CFBundleShortVersionString</key>",
    `  <string>${escapeXml(version)}</string>`,
    "  <key>CFBundleVersion</key>",
    `  <string>${escapeXml(version)}</string>`,
    "  <key>LSMinimumSystemVersion</key>",
    `  <string>${escapeXml(minimumSystemVersion)}</string>`,
    "  <key>NSHighResolutionCapable</key>",
    "  <true/>",
    "  <key>NSMicrophoneUsageDescription</key>",
    `  <string>${escapeXml(usage.NSMicrophoneUsageDescription)}</string>`,
    "  <key>NSSpeechRecognitionUsageDescription</key>",
    `  <string>${escapeXml(usage.NSSpeechRecognitionUsageDescription)}</string>`,
    "  <key>NSScreenCaptureUsageDescription</key>",
    `  <string>${escapeXml(usage.NSScreenCaptureUsageDescription)}</string>`,
    "  <key>CFBundleDocumentTypes</key>",
    "  <array>",
    "    <dict>",
    "      <key>CFBundleTypeExtensions</key>",
    "      <array>",
    "        <string>sayit</string>",
    "      </array>",
    "      <key>CFBundleTypeName</key>",
    "      <string>说吧! 扩展包</string>",
    "      <key>CFBundleTypeRole</key>",
    "      <string>Viewer</string>",
    "      <key>LSHandlerRank</key>",
    "      <string>Owner</string>",
    "      <key>LSItemContentTypes</key>",
    "      <array>",
    `        <string>${escapeXml(utiIdentifier)}</string>`,
    "      </array>",
    "    </dict>",
    "  </array>",
    "  <key>UTExportedTypeDeclarations</key>",
    "  <array>",
    "    <dict>",
    "      <key>UTTypeConformsTo</key>",
    "      <array>",
    "        <string>public.data</string>",
    "      </array>",
    "      <key>UTTypeDescription</key>",
    "      <string>说吧! 供应商插件或本地模型包</string>",
    "      <key>UTTypeIdentifier</key>",
    `      <string>${escapeXml(utiIdentifier)}</string>`,
    "      <key>UTTypeTagSpecification</key>",
    "      <dict>",
    "        <key>public.filename-extension</key>",
    "        <array>",
    "          <string>sayit</string>",
    "        </array>",
    "        <key>public.mime-type</key>",
    "        <array>",
    "          <string>application/x-sayit-package</string>",
    "        </array>",
    "      </dict>",
    "    </dict>",
    "  </array>",
    "</dict>",
    "</plist>",
    "",
  ];
  return lines.join("\n");
}

/** 校验 macOS 应用包暂存清单：禁止包含已废弃的 sayit-sdk，且全部二进制、Frameworks 与图标必须齐全。 */
export function validateMacStageEntries(entries) {
  const forbiddenSet = new Set(MAC_FORBIDDEN_FILES.map((name) => name.toLowerCase()));
  const present = new Set();

  for (const entry of entries) {
    const rel = toPosixRel(typeof entry === "string" ? entry : entry.destRel);
    const base = path.posix.basename(rel).toLowerCase();
    if (forbiddenSet.has(base)) {
      throw new Error(`macOS 原生应用包禁止包含废弃文件：${rel}`);
    }
    present.add(rel);
  }

  const required = [
    ...MAC_REQUIRED_BINARIES,
    ...MAC_REQUIRED_FRAMEWORKS,
    ...MAC_REQUIRED_RESOURCES,
  ];
  const missing = required.filter((rel) => !present.has(rel));
  if (missing.length > 0) {
    throw new Error(`macOS 原生应用包缺少必需文件：${missing.join(", ")}`);
  }
}

function collectFilesRecursive(rootDir, relPrefix, outFiles) {
  if (!existsSync(rootDir)) return;
  for (const entry of readdirSync(rootDir, { withFileTypes: true }).sort((a, b) =>
    a.name.localeCompare(b.name),
  )) {
    const src = path.join(rootDir, entry.name);
    const destRel = toPosixRel(path.posix.join(relPrefix, entry.name));
    if (entry.isDirectory()) {
      collectFilesRecursive(src, destRel, outFiles);
    } else if (entry.isFile()) {
      outFiles.push({ src: path.resolve(src), destRel, executable: false });
    }
  }
}

/**
 * 收集并校验 macOS 原生 `.app` 打包清单（纯函数，可用于离线测试与实际组装）。
 */
export function collectMacStagePlan({
  repoRoot = REPO_ROOT,
  nativeBinaryPath = path.join(repoRoot, "native/target/release/sayit-nsh"),
  mcpBinaryPath = path.join(repoRoot, "src-tauri/target/release/sayit-mcp"),
  llmBinaryPath = path.join(repoRoot, "src-tauri/binaries/sayit-llm-aarch64-apple-darwin"),
  appleSpeechBinaryPath = path.join(
    repoRoot,
    "src-tauri/binaries/sayit-apple-speech-aarch64-apple-darwin",
  ),
  runtimeLibDirs = null,
  iconPath = path.join(repoRoot, "src-tauri/icons/icon.icns"),
  resourcesDir = path.join(repoRoot, "src-tauri/resources"),
  bundleIdentifier = MAC_BUNDLE_IDENTIFIER,
  displayName = "说吧!",
  version = null,
  extraEntries = [],
} = {}) {
  const files = [];

  const executables = [
    { src: nativeBinaryPath, destRel: "Contents/MacOS/SayIt" },
    { src: mcpBinaryPath, destRel: "Contents/MacOS/sayit-mcp" },
    { src: llmBinaryPath, destRel: "Contents/MacOS/sayit-llm" },
    { src: appleSpeechBinaryPath, destRel: "Contents/MacOS/sayit-apple-speech" },
  ];
  for (const item of executables) {
    if (item.src && existsSync(item.src)) {
      files.push({ src: path.resolve(item.src), destRel: item.destRel, executable: true });
    }
  }

  const resolvedRuntimeDirs =
    runtimeLibDirs ??
    [
      path.join(repoRoot, "native/target/release/runtime-libs"),
      path.join(repoRoot, "native/target/release"),
    ];

  for (const frameworkRel of MAC_REQUIRED_FRAMEWORKS) {
    const libName = path.posix.basename(frameworkRel);
    const foundDir = resolvedRuntimeDirs.find((dir) => dir && existsSync(path.join(dir, libName)));
    if (foundDir) {
      files.push({
        src: path.resolve(foundDir, libName),
        destRel: frameworkRel,
        executable: false,
      });
    }
  }

  if (iconPath && existsSync(iconPath)) {
    files.push({
      src: path.resolve(iconPath),
      destRel: "Contents/Resources/icon.icns",
      executable: false,
    });
  }

  files.push({
    destRel: "Contents/Resources/nsh/app.json",
    content: buildMacNshAppJson({
      id: bundleIdentifier,
      name: displayName,
      version,
    }),
    executable: false,
  });

  if (resourcesDir && existsSync(path.join(resourcesDir, "licenses"))) {
    collectFilesRecursive(
      path.join(resourcesDir, "licenses"),
      "Contents/Resources/resources/licenses",
      files,
    );
  }

  for (const extra of extraEntries) {
    files.push({
      src: path.resolve(extra.src),
      destRel: toPosixRel(extra.destRel),
      executable: Boolean(extra.executable),
    });
  }

  validateMacStageEntries(files);

  return { files };
}

function runChecked(command, args, label, options = {}) {
  const result = spawnSync(command, args, {
    cwd: REPO_ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    ...options,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const detail = `${result.stdout || ""}\n${result.stderr || ""}`.trim();
    throw new Error(`${label}失败（退出码 ${result.status}）${detail ? `：\n${detail}` : ""}`);
  }
  return result.stdout || "";
}

function runCheckedInherit(command, args, label, env = process.env) {
  const result = spawnSync(command, args, {
    cwd: REPO_ROOT,
    stdio: "inherit",
    env,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`${label}失败（退出码 ${result.status}）`);
  }
}

function listFilesUnder(dir, prefix = "") {
  const results = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...listFilesUnder(full, rel));
    } else if (entry.isFile()) {
      results.push(rel);
    }
  }
  return results;
}

function buildMacArtifacts(buildEnv) {
  runCheckedInherit(
    process.execPath,
    ["scripts/build-llm-engine.mjs", "--force"],
    "构建本地大模型推理程序 sayit-llm",
    buildEnv,
  );
  runCheckedInherit(
    process.execPath,
    ["scripts/build-macos-speech.mjs", "--require-sdk-26"],
    "构建 Apple 语音识别助手",
    buildEnv,
  );

  const tauriTargetDir = path.resolve(
    buildEnv.CARGO_TARGET_DIR || path.join(REPO_ROOT, "src-tauri/target"),
  );
  repairIncompleteSherpaCache({ profile: "release", targetRoot: tauriTargetDir, env: buildEnv });
  const mcpSpec = buildSayitMcpCargoSpec(buildEnv);
  const mcpBuild = spawnCargo(mcpSpec.args, {
    cwd: REPO_ROOT,
    stdio: "inherit",
    env: mcpSpec.env,
  });
  if (mcpBuild.error) throw mcpBuild.error;
  if (mcpBuild.status !== 0) process.exit(mcpBuild.status ?? 1);

  const nativeTargetDir = path.resolve(
    buildEnv.CARGO_TARGET_DIR || path.join(REPO_ROOT, "native/target"),
  );
  repairIncompleteSherpaCache({ profile: "release", targetRoot: nativeTargetDir, env: buildEnv });
  const nativeBuild = spawnCargo(
    ["build", "--release", "--locked", "--manifest-path", "native/Cargo.toml"],
    { cwd: REPO_ROOT, stdio: "inherit", env: buildEnv },
  );
  if (nativeBuild.error) throw nativeBuild.error;
  if (nativeBuild.status !== 0) process.exit(nativeBuild.status ?? 1);

  return {
    nativeBinaryPath: path.join(nativeTargetDir, "release", "sayit-nsh"),
    mcpBinaryPath: path.join(tauriTargetDir, "release", "sayit-mcp"),
    nativeTargetDir,
    tauriTargetDir,
  };
}

function normalizeMachORpaths(appPath) {
  const macOsDir = path.join(appPath, "Contents/MacOS");
  const mainBinary = path.join(macOsDir, "SayIt");
  const frameworksDir = path.join(appPath, "Contents/Frameworks");
  const dylibNames = Array.from(
    new Set([
      ...MAC_REQUIRED_FRAMEWORKS.map((rel) => path.posix.basename(rel)),
      ...readdirSync(frameworksDir).filter((name) => name.endsWith(".dylib")),
    ]),
  ).sort();

  const normalizeRpaths = (binaryPath, { ensureFrameworks = false } = {}) => {
    const loadCommands = runChecked(
      "/usr/bin/otool",
      ["-l", binaryPath],
      `读取 ${path.basename(binaryPath)} rpath`,
    );
    const rpaths = parseMachORpaths(loadCommands);
    for (const rpath of rpaths) {
      if (!isAllowedMachORpath(rpath)) {
        runChecked(
          "/usr/bin/install_name_tool",
          ["-delete_rpath", rpath, binaryPath],
          `清理 ${path.basename(binaryPath)} 构建机 rpath (${rpath})`,
        );
      }
    }
    if (ensureFrameworks && !rpaths.includes("@executable_path/../Frameworks")) {
      runChecked(
        "/usr/bin/install_name_tool",
        ["-add_rpath", "@executable_path/../Frameworks", binaryPath],
        `为 ${path.basename(binaryPath)} 添加 Frameworks rpath`,
      );
    }
  };

  const rewriteRefs = (binaryPath) => {
    const deps = runChecked("/usr/bin/otool", ["-L", binaryPath], `检查动态库依赖 ${binaryPath}`)
      .split("\n")
      .slice(1)
      .map((line) => line.trim().split(/\s+/, 1)[0])
      .filter(Boolean);
    let usesFramework = false;
    for (const dep of deps) {
      const base = path.posix.basename(dep);
      const expected = `@rpath/${base}`;
      if (dylibNames.includes(base)) {
        usesFramework = true;
        if (dep !== expected) {
          runChecked(
            "/usr/bin/install_name_tool",
            ["-change", dep, expected, binaryPath],
            `重写 ${path.basename(binaryPath)} 的 ${base} 引用为 @rpath`,
          );
        }
      }
    }
    return usesFramework;
  };

  for (const entry of readdirSync(macOsDir, { withFileTypes: true }).sort((a, b) =>
    a.name.localeCompare(b.name),
  )) {
    if (!entry.isFile()) continue;
    const binaryPath = path.join(macOsDir, entry.name);
    const usesFramework = rewriteRefs(binaryPath);
    normalizeRpaths(binaryPath, { ensureFrameworks: binaryPath === mainBinary || usesFramework });
  }

  for (const libName of dylibNames) {
    const libPath = path.join(frameworksDir, libName);
    const currentId = runChecked("/usr/bin/otool", ["-D", libPath], `读取 ${libName} install_name`)
      .split("\n")
      .slice(1)
      .map((line) => line.trim())
      .find(Boolean);
    const expectedId = `@rpath/${libName}`;
    if (currentId !== expectedId) {
      runChecked(
        "/usr/bin/install_name_tool",
        ["-id", expectedId, libPath],
        `设置 ${libName} install_name 为 @rpath`,
      );
    }
    rewriteRefs(libPath);
    normalizeRpaths(libPath);
  }
}

/**
 * 使用免费 ad-hoc 身份（"-"）由内而外签署应用包，绝不使用 Apple Developer 证书。
 * 逐项签名而非直接对外层 `--deep`，以保留 `sayit-apple-speech` 的 `com.henjicc.sayit` 权限身份。
 */
function adHocSignAppBundle(appPath, bundleIdentifier) {
  const frameworksDir = path.join(appPath, "Contents/Frameworks");
  for (const name of readdirSync(frameworksDir).sort()) {
    if (!name.endsWith(".dylib")) continue;
    runChecked(
      "/usr/bin/codesign",
      ["--force", "--sign", "-", path.join(frameworksDir, name)],
      `ad-hoc 签名动态库 ${name}`,
    );
  }

  for (const helper of ["sayit-mcp", "sayit-llm"]) {
    runChecked(
      "/usr/bin/codesign",
      ["--force", "--sign", "-", path.join(appPath, "Contents/MacOS", helper)],
      `ad-hoc 签名辅助程序 ${helper}`,
    );
  }

  runChecked(
    "/usr/bin/codesign",
    [
      "--force",
      "--sign",
      "-",
      "--identifier",
      bundleIdentifier,
      path.join(appPath, "Contents/MacOS/sayit-apple-speech"),
    ],
    "ad-hoc 签名 Apple 语音识别助手",
  );

  runChecked(
    "/usr/bin/codesign",
    ["--force", "--sign", "-", "--identifier", bundleIdentifier, appPath],
    "ad-hoc 签名应用包",
  );
}

function verifyMacAppBundle(appPath) {
  const mainBinary = path.join(appPath, "Contents/MacOS/SayIt");
  runChecked(
    "/usr/bin/codesign",
    ["--verify", "--deep", "--strict", "--verbose=2", appPath],
    "校验应用包代码签名",
  );

  const archs = runChecked("/usr/bin/lipo", ["-archs", mainBinary], "校验主程序架构").trim();
  if (archs !== "arm64") {
    throw new Error(`macOS 主程序架构必须为 arm64，实际为：${archs}`);
  }

  const otoolOut = runChecked("/usr/bin/otool", ["-L", mainBinary], "校验主程序动态库链接");
  for (const frameworkRel of MAC_REQUIRED_FRAMEWORKS) {
    const expectedRef = `@rpath/${path.posix.basename(frameworkRel)}`;
    if (!otoolOut.includes(expectedRef)) {
      throw new Error(`主程序动态库引用缺少 ${expectedRef}：\n${otoolOut}`);
    }
  }

  const macOsDir = path.join(appPath, "Contents/MacOS");
  const frameworksDir = path.join(appPath, "Contents/Frameworks");
  const machOPaths = [
    ...readdirSync(macOsDir, { withFileTypes: true })
      .filter((entry) => entry.isFile())
      .map((entry) => path.join(macOsDir, entry.name)),
    ...readdirSync(frameworksDir, { withFileTypes: true })
      .filter((entry) => entry.isFile() && entry.name.endsWith(".dylib"))
      .map((entry) => path.join(frameworksDir, entry.name)),
  ];
  for (const binaryPath of machOPaths) {
    const loadCommands = runChecked(
      "/usr/bin/otool",
      ["-l", binaryPath],
      `校验 ${path.basename(binaryPath)} rpath`,
    );
    for (const rpath of parseMachORpaths(loadCommands)) {
      if (!isAllowedMachORpath(rpath)) {
        throw new Error(`Mach-O 包含未清理的外部 rpath：${binaryPath} -> ${rpath}`);
      }
    }
  }
}

function main() {
  if (process.platform !== "darwin") {
    throw new Error("package-native-macos.mjs 仅支持在 macOS 上运行。");
  }
  if (process.arch !== "arm64") {
    throw new Error(`macOS 仅支持 Apple Silicon (arm64)，当前架构为 ${process.arch}。`);
  }

  const options = parseMacPackageArgs(process.argv.slice(2));
  const signingMode = resolveMacSigningMode({
    devSign: options.devSign,
    adHoc: options.adHoc,
    ci: Boolean(process.env.CI),
    env: process.env,
  });
  const pkg = JSON.parse(readFileSync(path.join(REPO_ROOT, "package.json"), "utf8"));
  const tauriConf = JSON.parse(readFileSync(path.join(REPO_ROOT, "src-tauri/tauri.conf.json"), "utf8"));
  const macConf = JSON.parse(
    readFileSync(path.join(REPO_ROOT, "src-tauri/tauri.macos.conf.json"), "utf8"),
  );
  const version = pkg.version;
  const productName = tauriConf.productName || "说吧!";
  const mainBinaryName = tauriConf.mainBinaryName || "SayIt";
  const bundleIdentifier = tauriConf.identifier || MAC_BUNDLE_IDENTIFIER;
  const minimumSystemVersion =
    macConf.bundle?.macOS?.minimumSystemVersion || MAC_MINIMUM_SYSTEM_VERSION;

  const buildEnv = {
    ...withMacBuildEnv(process.env),
    MACOSX_DEPLOYMENT_TARGET: minimumSystemVersion,
  };

  const defaultNativeTargetDir = path.resolve(
    buildEnv.CARGO_TARGET_DIR || path.join(REPO_ROOT, "native/target"),
  );
  const defaultTauriTargetDir = path.resolve(
    buildEnv.CARGO_TARGET_DIR || path.join(REPO_ROOT, "src-tauri/target"),
  );
  let built = {
    nativeBinaryPath: path.join(defaultNativeTargetDir, "release", "sayit-nsh"),
    mcpBinaryPath: path.join(defaultTauriTargetDir, "release", "sayit-mcp"),
    nativeTargetDir: defaultNativeTargetDir,
    tauriTargetDir: defaultTauriTargetDir,
  };
  if (!options.skipBuild) {
    built = buildMacArtifacts(buildEnv);
  }

  const runtimeLibDirs = Array.from(
    new Set([
      path.join(built.nativeTargetDir, "release/runtime-libs"),
      path.join(REPO_ROOT, "native/target/release/runtime-libs"),
      path.join(built.nativeTargetDir, "release"),
      path.join(REPO_ROOT, "native/target/release"),
    ]),
  );

  const plan = collectMacStagePlan({
    repoRoot: REPO_ROOT,
    nativeBinaryPath: built.nativeBinaryPath,
    mcpBinaryPath: built.mcpBinaryPath,
    runtimeLibDirs,
    bundleIdentifier,
    displayName: productName,
    version,
  });

  const appRootDir = path.resolve(
    options.appDir || path.join(REPO_ROOT, "native/target/release/bundle/macos"),
  );
  const appPath = path.join(appRootDir, `${productName}.app`);
  rmSync(appPath, { recursive: true, force: true });
  mkdirSync(path.join(appPath, "Contents/MacOS"), { recursive: true });
  mkdirSync(path.join(appPath, "Contents/Frameworks"), { recursive: true });
  mkdirSync(path.join(appPath, "Contents/Resources"), { recursive: true });

  for (const file of plan.files) {
    const dest = path.join(appPath, file.destRel);
    mkdirSync(path.dirname(dest), { recursive: true });
    if (typeof file.content === "string") {
      writeFileSync(dest, file.content, "utf8");
    } else {
      copyFileSync(file.src, dest);
    }
    if (file.executable) {
      chmodSync(dest, 0o755);
    }
  }

  const rawInfoPlist = existsSync(path.join(REPO_ROOT, "src-tauri/Info.plist"))
    ? readFileSync(path.join(REPO_ROOT, "src-tauri/Info.plist"), "utf8")
    : "";
  const usageDescriptions = extractPlistUsageDescriptions(rawInfoPlist);
  const plistXml = buildMacInfoPlist({
    version,
    bundleIdentifier,
    bundleName: mainBinaryName,
    displayName: productName,
    executableName: mainBinaryName,
    minimumSystemVersion,
    usageDescriptions,
  });
  writeFileSync(path.join(appPath, "Contents/Info.plist"), plistXml, "utf8");

  // 二次核验磁盘 .app 目录：确认零 sayit-sdk 且所有必需文件均已落盘。
  validateMacStageEntries(listFilesUnder(appPath));

  normalizeMachORpaths(appPath);
  injectMacosLiquidGlassIcon(appPath, {
    requireActool: Boolean(process.env.CI) || options.requireActool,
    resign: false,
    ci: Boolean(process.env.CI),
  });
  if (signingMode === "p12") {
    signAppBundleWithP12(appPath, readSigningP12Env(process.env));
  } else if (signingMode === "dev") {
    signLocalAppBundle(appPath, { repoRoot: REPO_ROOT });
  } else {
    adHocSignAppBundle(appPath, bundleIdentifier);
  }
  verifyMacAppBundle(appPath);

  if (options.stageOnly) {
    console.log(`macOS 原生应用包已就绪（--stage-only）：${appPath}`);
    return;
  }

  const dmgOutputDir = path.resolve(
    options.outputDir || path.join(REPO_ROOT, "native/target/release/bundle/dmg"),
  );
  const dmgPath = path.join(dmgOutputDir, `SayIt_${version}_arm64.dmg`);
  runCheckedInherit(
    process.execPath,
    ["scripts/build-macos-dmg.mjs", appPath, dmgPath],
    "生成 macOS 安装映像 DMG",
    buildEnv,
  );
  console.log(`已生成 macOS 原生安装映像：${dmgPath}`);
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isEntrypoint) {
  main();
}
