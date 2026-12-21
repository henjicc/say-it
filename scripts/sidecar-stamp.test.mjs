import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import { canReuseSidecar, writeSidecarStamp } from "./sidecar-stamp.mjs";

function withTempDir(fn) {
  const dir = mkdtempSync(path.join(os.tmpdir(), "sayit-sidecar-stamp-"));
  try {
    fn(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("已有产物且源码指纹未变时跳过重建，源码修改或传 --force 时触发重建", () => {
  withTempDir((dir) => {
    const srcDir = path.join(dir, "src-tauri", "llm-engine");
    const binPath = path.join(dir, "src-tauri", "binaries", "sayit-llm.exe");
    const stampPath = path.join(dir, "src-tauri", "target", "sidecar-stamps", "llm.json");
    mkdirSync(srcDir, { recursive: true });
    mkdirSync(path.dirname(binPath), { recursive: true });

    const srcFile = path.join(srcDir, "main.rs");
    writeFileSync(srcFile, "fn main() {}", "utf8");
    // 产物缺失时必须构建。
    const missing = canReuseSidecar({
      name: "llm-engine",
      outputPath: binPath,
      stampPath,
      inputs: ["src-tauri/llm-engine"],
      rootDir: dir,
      argv: [],
      env: {},
    });
    assert.equal(missing.skip, false);

    // 构建完成后写入产物与指纹，再次检查应跳过。
    writeFileSync(binPath, "bin", "utf8");
    writeSidecarStamp(stampPath, { name: "llm-engine", fingerprint: missing.fingerprint });
    const reused = canReuseSidecar({
      name: "llm-engine",
      outputPath: binPath,
      stampPath,
      inputs: ["src-tauri/llm-engine"],
      rootDir: dir,
      argv: [],
      env: {},
    });
    assert.equal(reused.skip, true);

    // 显式 --force 或 CI 环境必须重编。
    assert.equal(
      canReuseSidecar({
        name: "llm-engine",
        outputPath: binPath,
        stampPath,
        inputs: ["src-tauri/llm-engine"],
        rootDir: dir,
        argv: ["--force"],
        env: {},
      }).skip,
      false,
    );
    assert.equal(
      canReuseSidecar({
        name: "llm-engine",
        outputPath: binPath,
        stampPath,
        inputs: ["src-tauri/llm-engine"],
        rootDir: dir,
        argv: [],
        env: { CI: "true" },
      }).skip,
      false,
    );

    // 修改源码内容后指纹失效，必须重编。
    writeFileSync(srcFile, "fn main() { println!(\"changed\"); }", "utf8");
    assert.equal(
      canReuseSidecar({
        name: "llm-engine",
        outputPath: binPath,
        stampPath,
        inputs: ["src-tauri/llm-engine"],
        rootDir: dir,
        argv: [],
        env: {},
      }).skip,
      false,
    );
  });
});

test("首次无指纹文件且现有产物晚于源码时直接补落指纹并跳过", () => {
  withTempDir((dir) => {
    const srcDir = path.join(dir, "src-tauri", "llm-engine");
    const binPath = path.join(dir, "src-tauri", "binaries", "sayit-llm.exe");
    const stampPath = path.join(dir, "src-tauri", "target", "sidecar-stamps", "llm.json");
    mkdirSync(srcDir, { recursive: true });
    mkdirSync(path.dirname(binPath), { recursive: true });

    const srcFile = path.join(srcDir, "main.rs");
    writeFileSync(srcFile, "fn main() {}", "utf8");
    writeFileSync(binPath, "bin", "utf8");
    const oldTime = new Date(Date.now() - 60_000);
    utimesSync(srcFile, oldTime, oldTime);

    const bootstrap = canReuseSidecar({
      name: "llm-engine",
      outputPath: binPath,
      stampPath,
      inputs: ["src-tauri/llm-engine"],
      rootDir: dir,
      argv: [],
      env: {},
    });
    assert.equal(bootstrap.skip, true);
    assert.equal(bootstrap.reason, "mtime-bootstrap");
  });
});

test("Linux CPU/Vulkan 共用 stamp 时切换变体必须重建", () => {
  withTempDir((dir) => {
    const srcDir = path.join(dir, "src-tauri", "llm-engine");
    const binPath = path.join(dir, "src-tauri", "binaries", "sayit-llm-x86_64-unknown-linux-gnu");
    const stampPath = path.join(dir, "src-tauri", "target", "sidecar-stamps", "llm-engine-linux-x64.json");
    mkdirSync(srcDir, { recursive: true });
    mkdirSync(path.dirname(binPath), { recursive: true });
    writeFileSync(path.join(srcDir, "main.rs"), "fn main() {}", "utf8");
    writeFileSync(binPath, "bin", "utf8");

    const initial = canReuseSidecar({
      name: "llm-engine",
      outputPath: binPath,
      stampPath,
      variant: "vulkan",
      inputs: ["src-tauri/llm-engine"],
      rootDir: dir,
      argv: [],
      env: {},
    });
    assert.equal(initial.skip, false);
    writeSidecarStamp(stampPath, { name: "llm-engine", fingerprint: initial.fingerprint, variant: "vulkan" });

    assert.equal(
      canReuseSidecar({
        name: "llm-engine",
        outputPath: binPath,
        stampPath,
        variant: "vulkan",
        inputs: ["src-tauri/llm-engine"],
        rootDir: dir,
        argv: [],
        env: {},
      }).skip,
      true,
    );
    assert.equal(
      canReuseSidecar({
        name: "llm-engine",
        outputPath: binPath,
        stampPath,
        variant: "cpu",
        inputs: ["src-tauri/llm-engine"],
        rootDir: dir,
        argv: [],
        env: {},
      }).skip,
      false,
    );
  });
});
