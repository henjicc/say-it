import assert from "node:assert/strict";
import test from "node:test";

import { planChecks, rustModuleFilterForFile } from "./check-changed.mjs";

test("纯文档改动不触发任何编译或测试", () => {
  const { steps } = planChecks(["README.md", "docs/task/macOS适配/识别时静音电脑回归检查.md"]);
  assert.deepEqual(steps, []);
});

test("常规 Rust + 前端功能改动只跑受影响模块，不跑无关子 crate、llm-engine 和生产打包", () => {
  const { steps } = planChecks(
    [
      "src-tauri/Cargo.toml",
      "src-tauri/src/desktop/mod.rs",
      "src-tauri/src/desktop/system_mute.rs",
      "src-tauri/src/application/dictation.rs",
      "src-tauri/src/macos_native.rs",
      "src-tauri/macos/SayItMacBridge.m",
      "ui/src/store/useDictPrefs.ts",
      "ui/src/views/dictation/DictationSections.tsx",
      "ui/src/i18n/locales/zh/dictation.ts",
    ],
    { platform: "win32" },
  );

  const commands = steps.map((s) => `${s.command} ${s.args.join(" ")}`);
  assert.equal(steps.length, 3);
  assert.equal(commands[0], "npm run typecheck");
  assert.match(commands[1], /^npx vitest related .*ui\/src\/i18n\/i18n\.test\.tsx.*--run --passWithNoTests$/);
  // desktop/mod.rs 应被同目录的 desktop/system_mute.rs 收敛，不扩大到整个 desktop::；
  // macOS 专属文件在 Windows 上不参与过滤。
  assert.equal(
    commands[2],
    "node scripts/run-rust-tests.mjs --bin say-it -- application::dictation desktop::system_mute",
  );
  for (const cmd of commands) {
    assert.doesNotMatch(cmd, /overlay-core|llm-engine|context-probe|ui:build|sdk-runtime/);
  }
});

test("仅改动脚本时只跑对应脚本测试", () => {
  const { steps } = planChecks(["scripts/check-changed.mjs", "scripts/sidecar-stamp.mjs"]);
  assert.deepEqual(
    steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["node --test scripts/check-changed.test.mjs scripts/sidecar-stamp.test.mjs"],
  );
});

test("改动特定子 crate 才触发对应子 crate 检查", () => {
  const core = planChecks(["src-tauri/crates/overlay-core/src/lib.rs"], { platform: "win32" });
  assert.deepEqual(
    core.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["cargo test --manifest-path src-tauri/Cargo.toml -p sayit-overlay-core"],
  );

  const mac = planChecks(["src-tauri/crates/overlay-macos/src/lib.rs"], { platform: "win32" });
  assert.deepEqual(
    mac.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["npm run check:mac-overlay"],
  );
});

test("rustModuleFilterForFile 跳过平台不匹配文件与入口文件", () => {
  assert.equal(rustModuleFilterForFile("src-tauri/src/main.rs", "win32"), null);
  assert.equal(rustModuleFilterForFile("src-tauri/src/macos_native.rs", "win32"), null);
  assert.equal(rustModuleFilterForFile("src-tauri/src/windows_native.rs", "darwin"), null);
  assert.equal(
    rustModuleFilterForFile("src-tauri/src/providers/sdk_runtime/upload_tests.rs", "win32")?.filter,
    "upload_tests",
  );
});
