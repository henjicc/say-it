import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import {
  readSigningP12Env,
  signAppBundleWithP12,
  signLocalAppBundle,
} from "./macos-dev-signing.mjs";

const repoRoot = resolve(fileURLToPath(new URL("..", import.meta.url)));
const ICON_NAME = "AppIcon";

function runChecked(command, args, label) {
  const result = spawnSync(command, args, {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const output = `${result.stdout || ""}\n${result.stderr || ""}`.trim();
    throw new Error(`${label}失败（退出码 ${result.status}）：\n${output}`);
  }
  return `${result.stdout || ""}\n${result.stderr || ""}`.trim();
}

function detectXcode26Actool() {
  const actool = spawnSync("/usr/bin/xcrun", ["--find", "actool"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  if (actool.status !== 0 || !actool.stdout.trim()) {
    return { available: false, reason: "未找到 Xcode actool" };
  }
  const sdk = spawnSync("/usr/bin/xcrun", ["--sdk", "macosx", "--show-sdk-version"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  const sdkVersion = sdk.status === 0 ? sdk.stdout.trim() : "";
  const major = Number.parseInt(sdkVersion.split(".")[0] || "", 10);
  if (!Number.isFinite(major) || major < 26) {
    return {
      available: false,
      reason: `当前 macOS SDK 版本为 ${sdkVersion || "未知"}，编译 .icon 需 Xcode 26+`,
    };
  }
  return { available: true, actoolPath: actool.stdout.trim(), sdkVersion };
}

export function injectMacosLiquidGlassIcon(
  appPath,
  { requireActool = false, resign = false, ci = Boolean(process.env.CI) } = {},
) {
  if (process.platform !== "darwin") {
    throw new Error("build-macos-icon.mjs 仅支持在 macOS 上运行。");
  }

  const tauriConfig = JSON.parse(readFileSync(resolve(repoRoot, "src-tauri/tauri.conf.json"), "utf8"));
  const macConfig = JSON.parse(readFileSync(resolve(repoRoot, "src-tauri/tauri.macos.conf.json"), "utf8"));
  const bundleIdentifier = tauriConfig.identifier;
  const minimumSystemVersion = macConfig.bundle?.macOS?.minimumSystemVersion || "15.5";
  const resolvedAppPath = resolve(
    appPath || resolve(repoRoot, `src-tauri/target/release/bundle/macos/${tauriConfig.productName}.app`),
  );
  const iconBundlePath = resolve(repoRoot, `src-tauri/icons/${ICON_NAME}.icon`);

  if (!existsSync(iconBundlePath)) {
    throw new Error(`缺少 macOS Liquid Glass 图标包：${iconBundlePath}`);
  }
  if (!existsSync(resolvedAppPath)) {
    throw new Error(`macOS 应用包不存在，请先构建 .app：${resolvedAppPath}`);
  }

  // 在修改 .app 内容与 Info.plist 之前先校验签名环境变量，防止半配置把现有有效签名破坏后再报错。
  const p12 = resign ? readSigningP12Env(process.env) : null;

  const probe = detectXcode26Actool();
  if (!probe.available) {
    if (requireActool) {
      throw new Error(`${probe.reason}，无法编译 macOS Liquid Glass Assets.car。`);
    }
    console.warn(`macos-icon: ${probe.reason}，跳过 Assets.car 编译（将回退至 icon.icns）。`);
    return { injected: false };
  }

  const tempDir = mkdtempSync(join(tmpdir(), "sayit-actool-"));
  try {
    runChecked(
      probe.actoolPath,
      [
        iconBundlePath,
        "--compile",
        tempDir,
        "--output-format",
        "human-readable-text",
        "--notices",
        "--warnings",
        "--errors",
        "--output-partial-info-plist",
        resolve(tempDir, "Info.plist"),
        "--app-icon",
        ICON_NAME,
        "--include-all-app-icons",
        "--enable-on-demand-resources",
        "NO",
        "--target-device",
        "mac",
        "--minimum-deployment-target",
        minimumSystemVersion,
        "--platform",
        "macosx",
      ],
      "编译 macOS Liquid Glass 图标（actool）",
    );

    const compiledCar = resolve(tempDir, "Assets.car");
    if (!existsSync(compiledCar) || statSync(compiledCar).size === 0) {
      throw new Error(`actool 未生成有效的 Assets.car：${compiledCar}`);
    }

    copyFileSync(compiledCar, resolve(resolvedAppPath, "Contents/Resources/Assets.car"));
    runChecked(
      "/usr/bin/plutil",
      ["-replace", "CFBundleIconName", "-string", ICON_NAME, resolve(resolvedAppPath, "Contents/Info.plist")],
      "写入 CFBundleIconName",
    );

    if (resign) {
      if (p12) {
        signAppBundleWithP12(resolvedAppPath, p12);
      } else if (!ci) {
        signLocalAppBundle(resolvedAppPath);
      } else {
        // CI 未配置固定自签名证书时回退免费 ad-hoc 签名（"-"），不带 --deep 以保留内层 sayit-apple-speech 既有签名。
        runChecked(
          "/usr/bin/codesign",
          ["--force", "--sign", "-", "--identifier", bundleIdentifier, resolvedAppPath],
          "重签注入 Assets.car 后的应用包",
        );
      }
    }

    console.log(`macos-icon: 已通过 macOS SDK ${probe.sdkVersion} 编译并注入 Assets.car -> ${resolvedAppPath}`);
    return { injected: true };
  } finally {
    rmSync(tempDir, { recursive: true, force: true });
  }
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  let requireActool = false;
  const positional = [];
  for (const arg of process.argv.slice(2)) {
    if (arg === "--require-actool") {
      requireActool = true;
    } else if (arg.startsWith("-")) {
      throw new Error(`未知参数：${arg}`);
    } else {
      positional.push(arg);
    }
  }
  injectMacosLiquidGlassIcon(positional[0], { requireActool, resign: true });
}
