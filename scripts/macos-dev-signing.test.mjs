import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  APP_BUNDLE_IDENTIFIER,
  DEV_BUNDLE_IDENTIFIER,
  MAC_SIGNING_P12_BASE64_ENV,
  MAC_SIGNING_P12_PASSWORD_ENV,
  ensureDevSigningIdentity,
  generateSelfSignedP12,
  prepareDevAppBundle,
  readSigningP12Env,
  signAppBundleWithP12,
  signLocalAppBundle,
} from "./macos-dev-signing.mjs";

const repoRoot = resolve(fileURLToPath(new URL("..", import.meta.url)));
const isMac = process.platform === "darwin";

function buildTinyMachO(outputPath, marker = "v1") {
  const sourcePath = `${outputPath}.c`;
  writeFileSync(sourcePath, `int main(void) { return ${marker.length}; }\n`);
  const result = spawnSync("/usr/bin/cc", ["-O2", "-o", outputPath, sourcePath], { encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  rmSync(sourcePath, { force: true });
}

test("自动生成本地开发证书并从旧 .local-data 钥匙串平滑迁移保持指纹不变", { skip: !isMac }, () => {
  const workspace = mkdtempSync(join(tmpdir(), "sayit-signing-test-"));
  try {
    const emptyRepo = join(workspace, "empty-repo");
    mkdirSync(emptyRepo, { recursive: true });
    const firstDir = join(workspace, "first");
    const created = ensureDevSigningIdentity({ repoRoot: emptyRepo, signingDir: firstDir });
    assert.equal(created.created, true);
    assert.match(created.fingerprint, /^[0-9a-f]{40}$/);

    const fakeRepo = join(workspace, "fake-repo");
    const legacyDir = join(fakeRepo, ".local-data/dev-signing");
    mkdirSync(legacyDir, { recursive: true });
    copyFileSync(created.keychain, join(legacyDir, "dev-signing.keychain-db"));
    copyFileSync(join(firstDir, "keychain-password"), join(legacyDir, "keychain-password"));

    const migratedDir = join(workspace, "migrated");
    const migrated = ensureDevSigningIdentity({ repoRoot: fakeRepo, signingDir: migratedDir });
    assert.equal(migrated.migrated, true);
    assert.equal(migrated.created, false);
    assert.equal(migrated.fingerprint, created.fingerprint);

    // 兼容不含 keychain-password 文件的旧版固定密码钥匙串。
    const legacyPasswordRepo = join(workspace, "legacy-password-repo");
    const legacyPasswordDir = join(legacyPasswordRepo, ".local-data/dev-signing");
    mkdirSync(legacyPasswordDir, { recursive: true });
    const legacyKeychain = join(legacyPasswordDir, "dev-signing.keychain-db");
    copyFileSync(created.keychain, legacyKeychain);
    const rekey = spawnSync(
      "/usr/bin/security",
      ["set-keychain-password", "-o", created.password, "-p", "sayit-dev", legacyKeychain],
      { encoding: "utf8" },
    );
    assert.equal(rekey.status, 0, rekey.stderr || rekey.stdout);

    const migratedLegacyDir = join(workspace, "migrated-legacy");
    const migratedLegacy = ensureDevSigningIdentity({
      repoRoot: legacyPasswordRepo,
      signingDir: migratedLegacyDir,
    });
    assert.equal(migratedLegacy.migrated, true);
    assert.equal(migratedLegacy.created, false);
    assert.equal(migratedLegacy.fingerprint, created.fingerprint);
  } finally {
    rmSync(workspace, { recursive: true, force: true });
  }
});

test("prepareDevAppBundle 打包开发应用壳、签名校验通过且未变时跳过重签", { skip: !isMac }, () => {
  const workspace = mkdtempSync(join(tmpdir(), "sayit-dev-app-test-"));
  try {
    const signingDir = join(workspace, "signing");
    const binaryPath = join(workspace, "say-it");
    buildTinyMachO(binaryPath, "v1");

    const first = prepareDevAppBundle(binaryPath, { repoRoot, signingDir });
    assert.equal(first.resigned, true);

    const plistCheck = spawnSync("/usr/bin/plutil", ["-lint", join(first.appPath, "Contents/Info.plist")], {
      encoding: "utf8",
    });
    assert.equal(plistCheck.status, 0, plistCheck.stderr || plistCheck.stdout);

    const verify = spawnSync("/usr/bin/codesign", ["--verify", "--deep", "--strict", first.appPath], {
      encoding: "utf8",
    });
    assert.equal(verify.status, 0, verify.stderr);

    const req = spawnSync("/usr/bin/codesign", ["-d", "-r-", first.appPath], { encoding: "utf8" });
    const reqOutput = `${req.stdout || ""}\n${req.stderr || ""}`;
    assert.match(reqOutput, new RegExp(`identifier "${DEV_BUNDLE_IDENTIFIER}" and certificate leaf = H"${first.fingerprint}"`));

    const second = prepareDevAppBundle(binaryPath, { repoRoot, signingDir });
    assert.equal(second.resigned, false);
    assert.equal(second.fingerprint, first.fingerprint);

    buildTinyMachO(binaryPath, "v2-updated-binary");
    const third = prepareDevAppBundle(binaryPath, { repoRoot, signingDir });
    assert.equal(third.resigned, true);
    assert.equal(third.fingerprint, first.fingerprint);
  } finally {
    rmSync(workspace, { recursive: true, force: true });
  }
});

test("signLocalAppBundle 由内到外签名并保留 Apple 语音助手主应用标识", { skip: !isMac }, () => {
  const workspace = mkdtempSync(join(tmpdir(), "sayit-local-app-test-"));
  try {
    const signingDir = join(workspace, "signing");
    const appPath = join(workspace, "SayItLocal.app");
    const macosDir = join(appPath, "Contents/MacOS");
    mkdirSync(macosDir, { recursive: true });
    writeFileSync(
      join(appPath, "Contents/Info.plist"),
      [
        '<?xml version="1.0" encoding="UTF-8"?>',
        '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">',
        '<plist version="1.0"><dict>',
        "<key>CFBundleExecutable</key><string>SayIt</string>",
        `<key>CFBundleIdentifier</key><string>${APP_BUNDLE_IDENTIFIER}</string>`,
        "<key>CFBundlePackageType</key><string>APPL</string>",
        "</dict></plist>",
      ].join(""),
    );
    const mainBin = join(macosDir, "SayIt");
    const speechBin = join(macosDir, "sayit-apple-speech");
    buildTinyMachO(mainBin, "main");
    buildTinyMachO(speechBin, "speech");
    chmodSync(mainBin, 0o755);
    chmodSync(speechBin, 0o755);

    const signing = signLocalAppBundle(appPath, { repoRoot, signingDir });

    const speechInfo = spawnSync("/usr/bin/codesign", ["-d", "--verbose=4", speechBin], { encoding: "utf8" });
    const speechOut = `${speechInfo.stdout || ""}\n${speechInfo.stderr || ""}`;
    assert.match(speechOut, new RegExp(`^Identifier=${APP_BUNDLE_IDENTIFIER}$`, "m"));

    const req = spawnSync("/usr/bin/codesign", ["-d", "-r-", appPath], { encoding: "utf8" });
    const reqOut = `${req.stdout || ""}\n${req.stderr || ""}`;
    assert.match(reqOut, new RegExp(`identifier "${APP_BUNDLE_IDENTIFIER}" and certificate leaf = H"${signing.fingerprint}"`));
  } finally {
    rmSync(workspace, { recursive: true, force: true });
  }
});

test("readSigningP12Env 正确识别空配置、完整配置并拒绝半配置", () => {
  assert.equal(readSigningP12Env({}), null);
  assert.deepEqual(
    readSigningP12Env({
      [MAC_SIGNING_P12_BASE64_ENV]: "  abc==  ",
      [MAC_SIGNING_P12_PASSWORD_ENV]: "  pass  ",
    }),
    { p12Base64: "abc==", p12Password: "pass" },
  );
  assert.throws(
    () => readSigningP12Env({ [MAC_SIGNING_P12_BASE64_ENV]: "abc==" }),
    /禁止半配置静默回退/,
  );
  assert.throws(
    () => readSigningP12Env({ [MAC_SIGNING_P12_PASSWORD_ENV]: "pass" }),
    /禁止半配置静默回退/,
  );
});

test("generateSelfSignedP12 与 signAppBundleWithP12 在无系统信任下校验通过且绑定固定证书指纹", { skip: !isMac }, () => {
  const workspace = mkdtempSync(join(tmpdir(), "sayit-p12-app-test-"));
  try {
    const generated = generateSelfSignedP12({ commonName: "SayIt Test Release", days: 30 });
    assert.match(generated.fingerprint, /^[0-9a-f]{40}$/);
    assert.ok(generated.p12Base64.length > 0);

    const appPath = join(workspace, "SayItRelease.app");
    const macosDir = join(appPath, "Contents/MacOS");
    mkdirSync(macosDir, { recursive: true });
    writeFileSync(
      join(appPath, "Contents/Info.plist"),
      [
        '<?xml version="1.0" encoding="UTF-8"?>',
        '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">',
        '<plist version="1.0"><dict>',
        "<key>CFBundleExecutable</key><string>SayIt</string>",
        `<key>CFBundleIdentifier</key><string>${APP_BUNDLE_IDENTIFIER}</string>`,
        "<key>CFBundlePackageType</key><string>APPL</string>",
        "</dict></plist>",
      ].join(""),
    );
    const mainBin = join(macosDir, "SayIt");
    const speechBin = join(macosDir, "sayit-apple-speech");
    buildTinyMachO(mainBin, "main");
    buildTinyMachO(speechBin, "speech");
    chmodSync(mainBin, 0o755);
    chmodSync(speechBin, 0o755);

    const signed = signAppBundleWithP12(appPath, {
      p12Base64: generated.p12Base64,
      p12Password: generated.password,
    });
    assert.equal(signed.fingerprint, generated.fingerprint);

    const speechInfo = spawnSync("/usr/bin/codesign", ["-d", "--verbose=4", speechBin], { encoding: "utf8" });
    const speechOut = `${speechInfo.stdout || ""}\n${speechInfo.stderr || ""}`;
    assert.match(speechOut, new RegExp(`^Identifier=${APP_BUNDLE_IDENTIFIER}$`, "m"));

    // 临时钥匙串已彻底删除后，仍应通过严格校验与 Designated Requirement 校验。
    const verify = spawnSync("/usr/bin/codesign", ["--verify", "--deep", "--strict", appPath], {
      encoding: "utf8",
    });
    assert.equal(verify.status, 0, verify.stderr);

    const req = spawnSync("/usr/bin/codesign", ["-d", "-r-", appPath], { encoding: "utf8" });
    const reqOut = `${req.stdout || ""}\n${req.stderr || ""}`;
    assert.match(
      reqOut,
      new RegExp(`identifier "${APP_BUNDLE_IDENTIFIER}" and certificate leaf = H"${generated.fingerprint}"`),
    );
  } finally {
    rmSync(workspace, { recursive: true, force: true });
  }
});
