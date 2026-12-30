import { existsSync, readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { withMacBuildEnv } from "./macos-build-env.mjs";
import { injectMacosLiquidGlassIcon } from "./build-macos-icon.mjs";
import {
  readSigningP12Env,
  signAppBundleWithP12,
  signLocalAppBundle,
} from "./macos-dev-signing.mjs";
import { buildWithFreshRelease, repairIncompleteSherpaCache, replacesLocalRelease } from "./rust-cache-guard.mjs";

const [command, ...args] = process.argv.slice(2);
if (!command) throw new Error("缺少 Tauri 子命令");

const env = withMacBuildEnv(process.env);
if (command === "dev" && env.SAYIT_DEV_SILENT === undefined) {
  // 开发模式默认静默驻留托盘，避免 Rust 重编重启时反复把主窗口弹到前台抢焦点；
  // 需要启动即弹窗时可显式传入 SAYIT_DEV_SILENT=0。
  env.SAYIT_DEV_SILENT = "1";
}
if (process.platform === "darwin" && process.arch !== "arm64") {
  throw new Error(`macOS 仅支持 Apple Silicon (arm64)，当前架构为 ${process.arch}。`);
}
if (process.platform === "darwin" && command === "dev") {
  // 开发版每次重编后先装入固定 SayItDev.app 并用用户级开发证书签名，系统授权才能跨编译与 worktree 保留。
  env.CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER = fileURLToPath(new URL("./macos-dev-runner.sh", import.meta.url));
  env.SAYIT_NODE_EXEC = process.execPath;
}
if (process.platform === "darwin" && command === "build") {
  env.APPLE_SIGNING_IDENTITY = "-";
}

function resolveTargetTriple(cliArgs) {
  for (let i = 0; i < cliArgs.length; i += 1) {
    const arg = cliArgs[i];
    if ((arg === "--target" || arg === "-t") && cliArgs[i + 1]) return cliArgs[i + 1];
    if (arg.startsWith("--target=")) return arg.slice("--target=".length) || null;
  }
  return null;
}

const isHelp = args.includes("--help") || args.includes("-h");
const willSignMacReleaseBundle =
  !isHelp &&
  process.platform === "darwin" &&
  command === "build" &&
  replacesLocalRelease(args) &&
  !args.includes("--no-bundle");
// 启动耗时的 Tauri 编译前先校验固定自签名 .p12 环境变量，避免半配置拖到构建末尾才报错。
const macReleaseP12 = willSignMacReleaseBundle ? readSigningP12Env(env) : null;
// Windows 的 npm 命令入口是 .cmd，不能直接作为 spawnSync 的可执行文件。
const require = createRequire(import.meta.url);
const tauriCli = require.resolve("@tauri-apps/cli/tauri.js");
const runTauri = () => {
  if (!isHelp && (command === "build" || command === "dev")) {
    const profile =
      command === "build"
        ? args.includes("--debug") || args.includes("-d")
          ? "debug"
          : "release"
        : args.includes("--release") || args.includes("-r")
          ? "release"
          : "debug";
    repairIncompleteSherpaCache({ profile, targetTriple: resolveTargetTriple(args), env });
  }
  return spawnSync(process.execPath, [tauriCli, command, ...args], {
    stdio: "inherit",
    env,
  });
};
const result = command === "build" ? buildWithFreshRelease(args, runTauri) : runTauri();
if (result.error) throw result.error;
if (result.status !== 0) process.exit(result.status ?? 1);
if (willSignMacReleaseBundle) {
  const { productName } = JSON.parse(readFileSync(resolve("src-tauri/tauri.conf.json"), "utf8"));
  const localAppPath = resolve(`src-tauri/target/release/bundle/macos/${productName}.app`);
  if (existsSync(localAppPath)) {
    const willResignWithCert = Boolean(macReleaseP12) || !env.CI;
    injectMacosLiquidGlassIcon(localAppPath, {
      requireActool: Boolean(env.CI),
      resign: !willResignWithCert,
      ci: Boolean(env.CI),
    });
    if (macReleaseP12) {
      signAppBundleWithP12(localAppPath, macReleaseP12);
    } else if (!env.CI) {
      signLocalAppBundle(localAppPath);
    }
  }
  const validateArgs = existsSync(localAppPath)
    ? ["scripts/validate-macos-bundle.mjs", localAppPath]
    : ["scripts/validate-macos-bundle.mjs"];
  const validation = spawnSync(
    process.execPath,
    validateArgs,
    { stdio: "inherit", env },
  );
  if (validation.error) throw validation.error;
  if (validation.status !== 0) process.exit(validation.status ?? 1);
}
