import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import {
  cargoLockPackageVersion,
  cargoPackageVersion,
  readRepoReleaseVersions,
  verifyReleaseVersion,
  versionFromTag,
} from "./verify-release-version.mjs";

test("tag 与各处版本号一致时通过", () => {
  assert.equal(
    verifyReleaseVersion("v0.4.0", {
      "package.json": "0.4.0",
      "src-tauri/tauri.conf.json": "0.4.0",
      "src-tauri/Cargo.toml": "0.4.0",
      "native/Cargo.toml": "0.4.0",
    }),
    "0.4.0",
  );
});

// 流水线全程只读 package.json 的版本来命名资产、拟标题、取 CHANGELOG 小节，
// 从不看 tag 本身：漏改版本号就会静默发出「tag 是新版、资产是旧版」的 Release。
test("版本号漏改时报错，并指出是哪一处", () => {
  assert.throws(
    () =>
      verifyReleaseVersion("v0.5.0", {
        "package.json": "0.4.0",
        "src-tauri/tauri.conf.json": "0.5.0",
      }),
    /package\.json 是 0\.4\.0/,
  );
});

test("只改了 package.json、忘了 tauri.conf.json 或 native/Cargo.toml 同样报错", () => {
  assert.throws(
    () =>
      verifyReleaseVersion("v0.5.0", {
        "package.json": "0.5.0",
        "src-tauri/tauri.conf.json": "0.4.0",
      }),
    /tauri\.conf\.json 是 0\.4\.0/,
  );
  assert.throws(
    () =>
      verifyReleaseVersion("v0.5.0", {
        "package.json": "0.5.0",
        "src-tauri/tauri.conf.json": "0.5.0",
        "src-tauri/Cargo.toml": "0.5.0",
        "native/Cargo.toml": "0.4.0",
      }),
    /native\/Cargo\.toml 是 0\.4\.0/,
  );
});

test("readRepoReleaseVersions 同时收集 native/Cargo.toml 与双 Cargo.lock 全部版本声明", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sayit-ver-"));
  try {
    fs.mkdirSync(path.join(dir, "src-tauri"), { recursive: true });
    fs.mkdirSync(path.join(dir, "native"), { recursive: true });
    fs.writeFileSync(path.join(dir, "package.json"), JSON.stringify({ version: "3.0.0" }));
    fs.writeFileSync(
      path.join(dir, "package-lock.json"),
      JSON.stringify({ version: "3.0.0", packages: { "": { version: "3.0.0" } } }),
    );
    fs.writeFileSync(
      path.join(dir, "src-tauri/tauri.conf.json"),
      JSON.stringify({ version: "3.0.0" }),
    );
    fs.writeFileSync(
      path.join(dir, "src-tauri/Cargo.toml"),
      '[package]\nname = "say-it"\nversion = "3.0.0"\n',
    );
    fs.writeFileSync(
      path.join(dir, "src-tauri/Cargo.lock"),
      'version = 4\n\n[[package]]\nname = "say-it"\nversion = "3.0.0"\n',
    );
    fs.writeFileSync(
      path.join(dir, "native/Cargo.toml"),
      '[package]\nname = "sayit-nsh"\nversion = "3.0.0"\n',
    );
    fs.writeFileSync(
      path.join(dir, "native/Cargo.lock"),
      'version = 4\n\n[[package]]\nname = "sayit-nsh"\nversion = "3.0.0"\n',
    );

    const versions = readRepoReleaseVersions(dir);
    assert.equal(versions["native/Cargo.toml"], "3.0.0");
    assert.equal(versions["src-tauri/Cargo.lock (say-it)"], "3.0.0");
    assert.equal(versions["native/Cargo.lock (sayit-nsh)"], "3.0.0");
    assert.equal(verifyReleaseVersion("v3.0.0", versions), "3.0.0");

    // 任一 Cargo.lock 未同步更新时，verify-version 必须直接拒绝（避免 --locked 发布中途失败）
    fs.writeFileSync(
      path.join(dir, "native/Cargo.lock"),
      'version = 4\n\n[[package]]\nname = "sayit-nsh"\nversion = "2.9.9"\n',
    );
    assert.throws(
      () => verifyReleaseVersion("v3.0.0", readRepoReleaseVersions(dir)),
      /native\/Cargo\.lock \(sayit-nsh\) 是 2\.9\.9/,
    );

    fs.writeFileSync(
      path.join(dir, "native/Cargo.lock"),
      'version = 4\n\n[[package]]\nname = "sayit-nsh"\nversion = "3.0.0"\n',
    );
    fs.writeFileSync(
      path.join(dir, "src-tauri/Cargo.lock"),
      'version = 4\n\n[[package]]\nname = "say-it"\nversion = "2.9.8"\n',
    );
    assert.throws(
      () => verifyReleaseVersion("v3.0.0", readRepoReleaseVersions(dir)),
      /src-tauri\/Cargo\.lock \(say-it\) 是 2\.9\.8/,
    );

    fs.writeFileSync(
      path.join(dir, "src-tauri/Cargo.lock"),
      'version = 4\n\n[[package]]\nname = "say-it"\nversion = "3.0.0"\n',
    );
    fs.writeFileSync(
      path.join(dir, "native/Cargo.toml"),
      '[package]\nname = "sayit-nsh"\nversion = "2.9.9"\n',
    );
    assert.throws(
      () => verifyReleaseVersion("v3.0.0", readRepoReleaseVersions(dir)),
      /native\/Cargo\.toml 是 2\.9\.9/,
    );
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("cargoLockPackageVersion 正确解析 Cargo.lock 中的包版本并兼容 CRLF 与同名依赖", () => {
  const lockText = [
    "# generated",
    "version = 4",
    "",
    "[[package]]",
    'name = "sayit-nsh"',
    'version = "0.1.0"',
    'source = "registry+https://github.com/rust-lang/crates.io-index"',
    "",
    "[[package]]",
    'name = "sayit-nsh"',
    'version = "2.3.0-beta.1"',
    "dependencies = [",
    ' "serde",',
    "]",
  ].join("\r\n");
  assert.equal(cargoLockPackageVersion(lockText, "sayit-nsh"), "2.3.0-beta.1");
  assert.equal(cargoLockPackageVersion(lockText, "missing-pkg"), undefined);
});

test("tag 形状不对时直接拒绝", () => {
  assert.throws(() => versionFromTag("0.4.0"), /必须形如 v1\.2\.3/);
  assert.throws(() => versionFromTag("v0.4"), /必须形如 v1\.2\.3/);
  assert.equal(versionFromTag("v1.2.3-beta.1"), "1.2.3-beta.1");
});

test("只读 Cargo.toml 中 [package] 小节的版本号", () => {
  const toml = '[workspace]\nmembers = ["a"]\n\n[package]\nname = "say-it"\nauthors = [\n  "x",\n]\nversion = "0.5.0-beta.4"\n\n[dependencies]\nfoo = { version = "1.0.0" }\n';
  assert.equal(cargoPackageVersion(toml), "0.5.0-beta.4");
});

test("传入 CHANGELOG 时同时强制校验该版本有非空更新日志", () => {
  const versions = { "package.json": "2.0.0" };
  assert.throws(
    () => verifyReleaseVersion("v2.0.0", versions, "# 更新日志\n\n## [1.0.0] - 2026-01-01\n\n- 旧版本。\n"),
    /not found in CHANGELOG\.md/,
  );
  assert.throws(
    () => verifyReleaseVersion("v2.0.0", versions, "# 更新日志\n\n## [2.0.0] - 2026-12-06\n\n### 新功能\n"),
    /non-empty/,
  );
  assert.equal(
    verifyReleaseVersion("v2.0.0", versions, "# 更新日志\n\n## [2.0.0] - 2026-12-06\n\n- 正式版发布。\n"),
    "2.0.0",
  );
});
