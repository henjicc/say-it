// 统一 Cargo 调用器：本地构建（build）与测试（test）优先走 `cargo gc` 分代回收，
// CI、未安装 `cargo-gc` 或显式禁用时自动回退原生 `cargo`。
import { spawnSync } from "node:child_process";

const GC_ELIGIBLE_SUBCOMMANDS = new Set(["build", "test"]);

let cachedCargoGcAvailable;

export function isCargoGcAvailable(probe = defaultProbe) {
  if (cachedCargoGcAvailable === undefined) {
    cachedCargoGcAvailable = probe();
  }
  return cachedCargoGcAvailable;
}

function defaultProbe() {
  const result = spawnSync("cargo", ["gc", "--version"], { stdio: "ignore" });
  return !result.error && result.status === 0;
}

export function shouldUseCargoGc(args, { env = process.env, gcAvailable } = {}) {
  const subcommand = args[0];
  if (!GC_ELIGIBLE_SUBCOMMANDS.has(subcommand)) return false;
  if (env.CI && env.CI !== "0" && env.CI !== "false") return false;
  if (env.SAYIT_NO_CARGO_GC === "1" || env.CARGO_GC_DISABLE === "1") return false;
  return gcAvailable ?? isCargoGcAvailable();
}

export function resolveCargoInvocation(args, options = {}) {
  if (shouldUseCargoGc(args, options)) {
    return { command: "cargo", args: ["gc", ...args], usedGc: true };
  }
  return { command: "cargo", args: [...args], usedGc: false };
}

export function spawnCargo(args, spawnOptions = {}, gcOptions = {}) {
  const invocation = resolveCargoInvocation(args, gcOptions);
  return spawnSync(invocation.command, invocation.args, spawnOptions);
}
