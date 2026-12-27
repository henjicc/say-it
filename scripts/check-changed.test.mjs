import assert from "node:assert/strict";
import test from "node:test";

import {
  nativeRustModuleFilterForFile,
  planChecks,
  rustModuleFilterForFile,
} from "./check-changed.mjs";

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
  assert.equal(steps.length, 4);
  assert.equal(commands[0], "npm run typecheck");
  assert.match(commands[1], /^npx vitest related .*ui\/src\/i18n\/i18n\.test\.tsx.*--run --passWithNoTests$/);
  // desktop/mod.rs 应被同目录的 desktop/system_mute.rs 收敛，不扩大到整个 desktop::；
  // macOS 专属文件在 Windows 上不参与过滤；被 native 复用的 desktop/system_mute.rs 同步触发 native:test。
  assert.equal(
    commands[2],
    "node scripts/run-rust-tests.mjs --bin say-it -- application::dictation desktop::system_mute",
  );
  assert.equal(commands[3], "npm run native:test");
  for (const cmd of commands) {
    assert.doesNotMatch(cmd, /overlay-core|llm-engine|context-probe|ui:build|sdk-runtime/);
  }
});

test("仅改动脚本时只跑对应脚本测试", () => {
  const { steps } = planChecks([
    "scripts/check-changed.mjs",
    "scripts/sidecar-stamp.mjs",
    "scripts/package-native-windows.mjs",
  ]);
  assert.deepEqual(
    steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    [
      "node --test scripts/check-changed.test.mjs scripts/package-native.test.mjs scripts/sidecar-stamp.test.mjs",
    ],
  );
});

test("改动特定子 crate 才触发对应子 crate 检查", () => {
  const core = planChecks(["src-tauri/crates/overlay-core/src/lib.rs"], { platform: "win32" });
  assert.deepEqual(
    core.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    [
      "cargo test --manifest-path src-tauri/Cargo.toml -p sayit-overlay-core",
      "npm run native:test",
    ],
  );

  const mac = planChecks(["src-tauri/crates/overlay-macos/src/lib.rs"], { platform: "win32" });
  assert.deepEqual(
    mac.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["npm run check:mac-overlay"],
  );

  const sdkHost = planChecks(["src-tauri/crates/sayit-sdk-host/src/host.rs"], { platform: "win32" });
  assert.deepEqual(
    sdkHost.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["npm run test:rust -- -p sayit-sdk-host", "npm run native:test"],
  );
});

test("改动 native/ 或 shared/ 路由到 native:test，单个 native/src/*.rs 文件收敛到模块过滤词", () => {
  const singleFile = planChecks(["native/src/identity.rs"], { platform: "win32" });
  assert.deepEqual(
    singleFile.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["npm run native:test -- identity"],
  );

  const nestedSingleFile = planChecks(["native/src/engine/cloud.rs"], { platform: "darwin" });
  assert.deepEqual(
    nestedSingleFile.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["npm run native:test -- engine::cloud"],
  );

  const multipleNativeFiles = planChecks(["native/src/identity.rs", "native/src/mcp.rs"], {
    platform: "win32",
  });
  assert.deepEqual(
    multipleNativeFiles.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["npm run native:test"],
  );

  const sharedChange = planChecks(["shared/asr-models.json"], { platform: "win32" });
  assert.deepEqual(
    sharedChange.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["npm run native:test"],
  );

  const otherPlatformOnly = planChecks(["native/src/delivery/macos.rs"], { platform: "win32" });
  assert.deepEqual(otherPlatformOnly.steps, []);

  const windowsOnlyNativeOnDarwin = planChecks(
    [
      "native/windows/sayit.rc",
      "native/windows/sayit.manifest",
      "native/src/ime_candidate.rs",
      "native/src/ime_panel.rs",
      "native/src/texture.rs",
      "native/src/pointer.rs",
      "native/src/screenshot.rs",
      "native/src/context_probe.rs",
      "native/src/win_hotkey.rs",
    ],
    { platform: "darwin" },
  );
  assert.deepEqual(windowsOnlyNativeOnDarwin.steps, []);

  const windowsOnlyNativeOnWin32 = planChecks(["native/src/ime_panel.rs"], { platform: "win32" });
  assert.deepEqual(
    windowsOnlyNativeOnWin32.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["npm run native:test -- ime_panel"],
  );
});

test("rustModuleFilterForFile 与 nativeRustModuleFilterForFile 跳过平台不匹配文件与入口文件", () => {
  assert.equal(rustModuleFilterForFile("src-tauri/src/main.rs", "win32"), null);
  assert.equal(rustModuleFilterForFile("src-tauri/src/macos_native.rs", "win32"), null);
  assert.equal(rustModuleFilterForFile("src-tauri/src/windows_native.rs", "darwin"), null);
  assert.equal(
    rustModuleFilterForFile("src-tauri/src/providers/sdk_runtime/upload_tests.rs", "win32")?.filter,
    "upload_tests",
  );
  assert.equal(nativeRustModuleFilterForFile("native/src/main.rs", "win32"), null);
  assert.equal(nativeRustModuleFilterForFile("native/src/lib.rs", "win32"), null);
  assert.equal(nativeRustModuleFilterForFile("native/src/delivery/macos.rs", "win32"), null);
  for (const winFile of [
    "native/src/win_hotkey.rs",
    "native/src/context_probe.rs",
    "native/src/ime_candidate.rs",
    "native/src/ime_panel.rs",
    "native/src/texture.rs",
    "native/src/pointer.rs",
    "native/src/screenshot.rs",
  ]) {
    assert.equal(nativeRustModuleFilterForFile(winFile, "darwin"), null);
  }
  assert.equal(nativeRustModuleFilterForFile("native/src/delivery/macos.rs", "darwin")?.filter, "delivery::macos");
});
