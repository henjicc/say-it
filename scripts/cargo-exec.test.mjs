import assert from "node:assert/strict";
import test from "node:test";

import { resolveCargoInvocation } from "./cargo-exec.mjs";

test("本地 build 与 test 在安装 cargo-gc 时自动包装为 cargo gc", () => {
  assert.deepEqual(
    resolveCargoInvocation(["build", "--release"], { env: {}, gcAvailable: true }),
    { command: "cargo", args: ["gc", "build", "--release"], usedGc: true },
  );
  assert.deepEqual(
    resolveCargoInvocation(["test", "--manifest-path", "src-tauri/Cargo.toml"], { env: {}, gcAvailable: true }),
    { command: "cargo", args: ["gc", "test", "--manifest-path", "src-tauri/Cargo.toml"], usedGc: true },
  );
});

test("非 build/test 子命令不走 cargo gc", () => {
  for (const sub of ["check", "clean", "metadata", "run"]) {
    assert.deepEqual(
      resolveCargoInvocation([sub, "--manifest-path", "src-tauri/Cargo.toml"], { env: {}, gcAvailable: true }),
      { command: "cargo", args: [sub, "--manifest-path", "src-tauri/Cargo.toml"], usedGc: false },
    );
  }
});

test("CI、禁用环境变量或未安装 cargo-gc 时自动回退原生 cargo", () => {
  assert.equal(resolveCargoInvocation(["test"], { env: { CI: "true" }, gcAvailable: true }).usedGc, false);
  assert.equal(resolveCargoInvocation(["build"], { env: { SAYIT_NO_CARGO_GC: "1" }, gcAvailable: true }).usedGc, false);
  assert.equal(resolveCargoInvocation(["build"], { env: { CARGO_GC_DISABLE: "1" }, gcAvailable: true }).usedGc, false);
  assert.equal(resolveCargoInvocation(["build"], { env: {}, gcAvailable: false }).usedGc, false);
});
