import assert from "node:assert/strict";
import test from "node:test";

import { evaluateRustTestGuard } from "./run-rust-tests.mjs";

test("本地无过滤词时拦截全量 Rust 测试", () => {
  assert.equal(evaluateRustTestGuard([], {}).allowed, false);
  assert.equal(evaluateRustTestGuard(["--bin", "say-it"], {}).allowed, false);
  assert.equal(evaluateRustTestGuard(["--bin", "say-it", "--", "--nocapture"], {}).allowed, false);
});

test("本地带过滤词、子包限定、--no-run、--all-tests 或 CI 环境放行", () => {
  assert.equal(evaluateRustTestGuard(["--bin", "say-it", "system_mute"], {}).allowed, true);
  assert.equal(
    evaluateRustTestGuard(["--bin", "say-it", "--", "application::dictation"], {}).allowed,
    true,
  );
  assert.equal(evaluateRustTestGuard(["-p", "sayit-overlay-core"], {}).allowed, true);
  assert.equal(evaluateRustTestGuard(["--no-run"], {}).allowed, true);

  const explicit = evaluateRustTestGuard(["--all-tests"], {});
  assert.equal(explicit.allowed, true);
  assert.deepEqual(explicit.forwardArgs, []);

  assert.equal(evaluateRustTestGuard([], { CI: "true" }).allowed, true);
  assert.equal(evaluateRustTestGuard([], { SAYIT_FULL_TEST: "1" }).allowed, true);
});
