import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  isNativeSharedDependency,
  isSdkHostDependency,
  nativeRustModuleFilterForFile,
  planChecks,
  rustModuleFilterForFile,
} from "./check-changed.mjs";

const REPO_ROOT = path.resolve(fileURLToPath(new URL("..", import.meta.url)));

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

function collectRustFiles(dir) {
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...collectRustFiles(full));
    } else if (entry.isFile() && entry.name.endsWith(".rs")) {
      results.push(full);
    }
  }
  return results;
}

test("native/src 中所有通过 #[path] 或 include! 挂载的 src-tauri/src 文件都已登记到 isNativeSharedDependency", () => {
  const nativeSrcDir = path.join(REPO_ROOT, "native/src");
  const refPattern = /(?:#\[path\s*=\s*"([^"]+)"\]|include!\s*\(\s*"([^"]+)"\s*\))/g;
  const missing = [];

  for (const filePath of collectRustFiles(nativeSrcDir)) {
    const content = fs.readFileSync(filePath, "utf8");
    for (const match of content.matchAll(refPattern)) {
      const rawTarget = (match[1] || match[2] || "").replace(/\\/g, "/");
      const markerIndex = rawTarget.indexOf("src-tauri/src/");
      if (markerIndex === -1) continue;
      const rel = rawTarget.slice(markerIndex);
      if (!isNativeSharedDependency(rel, "win32") && !isNativeSharedDependency(rel, "darwin")) {
        missing.push(rel);
      }
    }
  }

  assert.deepEqual(missing, []);
});

function toRepoPosix(absPath) {
  return path.relative(REPO_ROOT, absPath).replace(/\\/g, "/");
}

function extractInlineModBody(source, openBraceIndex) {
  let depth = 0;
  for (let i = openBraceIndex; i < source.length; i += 1) {
    const ch = source[i];
    if (ch === "{") depth += 1;
    else if (ch === "}") {
      depth -= 1;
      if (depth === 0) return source.slice(openBraceIndex + 1, i);
    }
  }
  return "";
}

function collectTopLevelExternalMods(body) {
  const names = [];
  let depth = 0;
  let pendingCfgNotSdkHost = false;
  for (const rawLine of body.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (depth === 0) {
      if (line.includes("cfg(not(sayit_sdk_host))")) {
        pendingCfgNotSdkHost = true;
      } else if (!line.startsWith("#[") && !line.startsWith("//") && line.length > 0) {
        const modMatch = /^(?:pub(?:\([^)]*\))?\s+)?mod\s+([a-zA-Z0-9_]+)\s*;/.exec(line);
        if (modMatch && !pendingCfgNotSdkHost) {
          names.push(modMatch[1]);
        }
        pendingCfgNotSdkHost = false;
      }
    }
    for (const ch of rawLine) {
      if (ch === "{") depth += 1;
      else if (ch === "}") depth = Math.max(0, depth - 1);
    }
  }
  return names;
}

function resolveRustModuleFile(baseDir, modName) {
  const fileCandidate = path.join(baseDir, `${modName}.rs`);
  if (fs.existsSync(fileCandidate)) return fileCandidate;
  const dirCandidate = path.join(baseDir, modName, "mod.rs");
  if (fs.existsSync(dirCandidate)) return dirCandidate;
  return null;
}

function collectSdkHostMountedSrcTauriFiles() {
  const libRs = path.join(REPO_ROOT, "src-tauri/crates/sayit-sdk-host/src/lib.rs");
  const visited = new Set();
  const mounted = new Set();
  const pathAttrPattern =
    /#\[path\s*=\s*"([^"]+)"\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+([a-zA-Z0-9_]+)\s*([;{])/g;

  function scanFile(filePath) {
    const abs = path.resolve(filePath);
    if (visited.has(abs) || !fs.existsSync(abs)) return;
    visited.add(abs);
    const content = fs.readFileSync(abs, "utf8");
    const fileDir = path.dirname(abs);

    for (const match of content.matchAll(pathAttrPattern)) {
      const rawTarget = match[1].replace(/\\/g, "/");
      const delim = match[3];
      const resolved = path.resolve(fileDir, rawTarget);
      if (delim === ";") {
        const rel = toRepoPosix(resolved);
        if (rel.startsWith("src-tauri/src/")) {
          mounted.add(rel);
          if (rel.endsWith("/mod.rs")) {
            const modDir = path.dirname(resolved);
            const modContent = fs.readFileSync(resolved, "utf8");
            for (const child of collectTopLevelExternalMods(modContent)) {
              const childFile = resolveRustModuleFile(modDir, child);
              if (childFile) {
                const childRel = toRepoPosix(childFile);
                if (childRel.startsWith("src-tauri/src/")) {
                  mounted.add(childRel);
                  scanFile(childFile);
                }
              }
            }
          }
          scanFile(resolved);
        }
      } else if (delim === "{") {
        const braceIdx = match.index + match[0].length - 1;
        const body = extractInlineModBody(content, braceIdx);
        for (const child of collectTopLevelExternalMods(body)) {
          const childFile = resolveRustModuleFile(resolved, child);
          if (childFile) {
            const childRel = toRepoPosix(childFile);
            if (childRel.startsWith("src-tauri/src/")) {
              mounted.add(childRel);
              scanFile(childFile);
            }
          }
        }
      }
    }
  }

  scanFile(libRs);
  return Array.from(mounted).sort();
}

test("sayit-sdk-host/src/lib.rs 中所有通过 #[path] 挂载的 src-tauri/src 模块都已登记到 isSdkHostDependency 与 isNativeSharedDependency", () => {
  const mountedFiles = collectSdkHostMountedSrcTauriFiles();
  assert.ok(mountedFiles.length > 0, "应扫描到 sayit-sdk-host 通过 #[path] 挂载的模块");
  const missingSdkHost = [];
  const missingNative = [];
  for (const rel of mountedFiles) {
    if (!isSdkHostDependency(rel, "win32") && !isSdkHostDependency(rel, "darwin")) {
      missingSdkHost.push(rel);
    }
    if (!isNativeSharedDependency(rel, "win32") && !isNativeSharedDependency(rel, "darwin")) {
      missingNative.push(rel);
    }
  }
  assert.deepEqual(missingSdkHost, []);
  assert.deepEqual(missingNative, []);
});

test("改动 sayit-sdk-host 经 #[path] 挂载的 src-tauri/src 模块同时触发 sayit-sdk-host 单测与 native:test", () => {
  for (const mountedFile of [
    "src-tauri/src/async_rt.rs",
    "src-tauri/src/i18n.rs",
    "src-tauri/src/stack_diagnostics.rs",
    "src-tauri/src/providers/apple_speech.rs",
    "src-tauri/src/providers/local_llm.rs",
    "src-tauri/src/providers/plugin_runtime.rs",
    "src-tauri/src/application/assistant_tts.rs",
    "src-tauri/src/application/customization.rs",
    "src-tauri/src/application/official_models.rs",
    "src-tauri/src/application/updater.rs",
    "src-tauri/src/ime/session.rs",
    "src-tauri/src/ocr/types.rs",
  ]) {
    for (const platform of ["win32", "darwin"]) {
      const { steps } = planChecks([mountedFile], { platform });
      const commands = steps.map((s) => `${s.command} ${s.args.join(" ")}`);
      assert.ok(
        commands.includes("npm run test:rust -- -p sayit-sdk-host"),
        `${mountedFile} (${platform}) 应触发 sayit-sdk-host 单测，实际：${commands.join(" | ")}`,
      );
      assert.ok(
        commands.includes("npm run native:test"),
        `${mountedFile} (${platform}) 应触发 native:test，实际：${commands.join(" | ")}`,
      );
    }
  }

  // providers/local_asr/* 在 cfg(sayit_sdk_host) 下未挂载，不触发 sayit-sdk-host 单测
  const localAsrOnly = planChecks(["src-tauri/src/providers/local_asr/opening.rs"], {
    platform: "darwin",
  });
  assert.ok(
    !localAsrOnly.steps.some((s) => s.args.includes("sayit-sdk-host")),
    "未挂载的 local_asr/opening.rs 不应触发 sayit-sdk-host 单测",
  );
  assert.ok(!localAsrOnly.steps.some((s) => s.args.includes("native:test")));

  // ime 平台专属文件按平台过滤
  assert.equal(isSdkHostDependency("src-tauri/src/ime/neural.rs", "win32"), true);
  assert.equal(isSdkHostDependency("src-tauri/src/ime/neural.rs", "darwin"), false);
  assert.equal(isSdkHostDependency("src-tauri/src/ime/unsupported.rs", "darwin"), true);
  assert.equal(isSdkHostDependency("src-tauri/src/ime/unsupported.rs", "win32"), false);
});

test("改动 native 共享挂载的 src-tauri 模块按平台触发 native:test，非共享文件不误触发", () => {
  for (const sharedFile of [
    "src-tauri/src/providers/credential_vault.rs",
    "src-tauri/src/providers/custom_llm.rs",
    "src-tauri/src/providers/registry.rs",
    "src-tauri/src/providers/local_asr/itn.rs",
    "src-tauri/src/application/local_rules_engine.rs",
    "src-tauri/src/application/local_rules_schema.rs",
    "src-tauri/src/application/smart_prompt.rs",
    "src-tauri/src/application/scene_apps.rs",
    "src-tauri/src/application/learning/correction.rs",
    "src-tauri/src/application/model_version.rs",
    "src-tauri/src/nsh_wire.rs",
    "src-tauri/src/cancellation.rs",
    "src-tauri/src/obs_overlay/server.rs",
    "src-tauri/src/desktop/cue_player/audio.rs",
    "src-tauri/src/desktop/audio_player.rs",
    "src-tauri/src/active_app_context/blocked.rs",
    "src-tauri/src/text_align/align.rs",
    "src-tauri/src/temporary_audio.rs",
  ]) {
    for (const platform of ["win32", "darwin"]) {
      const { steps } = planChecks([sharedFile], { platform });
      const commands = steps.map((s) => `${s.command} ${s.args.join(" ")}`);
      assert.ok(
        commands.includes("npm run native:test"),
        `${sharedFile} (${platform}) 应触发 native:test，实际：${commands.join(" | ")}`,
      );
    }
  }

  // Windows 专属共享文件只在 win32 触发 native:test
  for (const winShared of [
    "src-tauri/src/windows_native.rs",
    "src-tauri/src/desktop/native_win/spout.rs",
    "src-tauri/src/active_app_context/uia_point.rs",
  ]) {
    assert.equal(isNativeSharedDependency(winShared, "win32"), true);
    assert.equal(isNativeSharedDependency(winShared, "darwin"), false);
  }

  // macOS 专属共享文件只在 darwin 触发 native:test
  assert.equal(isNativeSharedDependency("src-tauri/src/macos_native.rs", "darwin"), true);
  assert.equal(isNativeSharedDependency("src-tauri/src/macos_native.rs", "win32"), false);

  // 未被 native 挂载的同目录文件不误触发 native:test
  const nonShared = planChecks(["src-tauri/src/active_app_context/mod.rs"], { platform: "darwin" });
  assert.ok(!nonShared.steps.some((s) => s.args.includes("native:test")));

  // 打包校验与 llm-engine 构建脚本路由到 package-native.test.mjs
  const scriptSteps = planChecks([
    "scripts/validate-macos-bundle.mjs",
    "scripts/build-llm-engine.mjs",
  ]);
  assert.deepEqual(
    scriptSteps.steps.map((s) => `${s.command} ${s.args.join(" ")}`),
    ["node --test scripts/package-native.test.mjs"],
  );
});
