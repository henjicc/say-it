import { existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { withMacBuildEnv } from "./macos-build-env.mjs";
import { signLocalAppBundle } from "./macos-dev-signing.mjs";
import { buildWithFreshRelease, replacesLocalRelease } from "./rust-cache-guard.mjs";

const [command, ...args] = process.argv.slice(2);
if (!command) throw new Error("缺少 Tauri 子命令");

const env = withMacBuildEnv(process.env);
const hasExternalAppleSigning = Boolean(env.APPLE_SIGNING_IDENTITY || env.APPLE_CERTIFICATE);
if (process.platform === "darwin" && command === "dev") {
  // 开发版每次重编后先装入固定 SayItDev.app 并用用户级开发证书签名，系统授权才能跨编译与 worktree 保留。
  const triple = process.arch === "arm64" ? "AARCH64_APPLE_DARWIN" : "X86_64_APPLE_DARWIN";
  env[`CARGO_TARGET_${triple}_RUNNER`] = fileURLToPath(new URL("./macos-dev-runner.sh", import.meta.url));
  env.SAYIT_NODE_EXEC = process.execPath;
}
if (
  process.platform === "darwin" &&
  command === "build" &&
  !hasExternalAppleSigning
) {
  env.APPLE_SIGNING_IDENTITY = "-";
}

// Windows 的 npm 命令入口是 .cmd，不能直接作为 spawnSync 的可执行文件。
const require = createRequire(import.meta.url);
const tauriCli = require.resolve("@tauri-apps/cli/tauri.js");
const runTauri = () =>
  spawnSync(process.execPath, [tauriCli, command, ...args], {
    stdio: "inherit",
    env,
  });
const result = command === "build" ? buildWithFreshRelease(args, runTauri) : runTauri();
if (result.error) throw result.error;
if (result.status !== 0) process.exit(result.status ?? 1);
if (
  process.platform === "darwin" &&
  command === "build" &&
  replacesLocalRelease(args) &&
  !args.includes("--no-bundle")
) {
  const localAppPath = resolve("src-tauri/target/release/bundle/macos/说吧！.app");
  if (!env.CI && !hasExternalAppleSigning && existsSync(localAppPath)) {
    signLocalAppBundle(localAppPath);
  }
  const validation = spawnSync(
    process.execPath,
    ["scripts/validate-macos-bundle.mjs"],
    { stdio: "inherit", env },
  );
  if (validation.error) throw validation.error;
  if (validation.status !== 0) process.exit(validation.status ?? 1);
}
