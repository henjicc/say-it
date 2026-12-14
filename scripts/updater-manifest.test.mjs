import assert from "node:assert/strict";
import crypto from "node:crypto";
import test from "node:test";

import {
  LATEST_TAG,
  buildAssetUrls,
  buildSiteLatestScript,
  compareSemver,
  isPrerelease,
  mergeReleaseIntoManifest,
  selectCnbReleasesToPrune,
  shouldAdvanceStableLatest,
  signManifestPayload,
  verifySignedManifest,
} from "./updater-manifest.mjs";

function makeRelease(version) {
  return {
    version,
    tag: `v${version}`,
    pubDate: "2026-12-06T00:00:00.000Z",
    prerelease: isPrerelease(version),
    notes: `- 版本 ${version}`,
    releaseUrl: `https://github.com/henjicc/say-it/releases/tag/v${version}`,
    assets: {},
  };
}

test("语义化版本比较正确处理正式版、测试版与多位数序号", () => {
  assert.equal(compareSemver("2.0.0", "2.0.0-beta.1"), 1);
  assert.equal(compareSemver("2.0.0-beta.2", "2.0.0-beta.1"), 1);
  assert.equal(compareSemver("2.0.0-beta.10", "2.0.0-beta.2"), 1);
  assert.equal(compareSemver("2.0.1-beta.1", "2.0.0"), 1);
  assert.equal(compareSemver("2.0.0", "2.0.0"), 0);
});

test("发布 beta 不覆盖已有正式版；发布更高正式版同时推进 beta 通道", () => {
  const step1 = mergeReleaseIntoManifest(null, makeRelease("2.0.0"));
  assert.equal(step1.channels.stable.version, "2.0.0");
  assert.equal(step1.channels.beta.version, "2.0.0");

  const step2 = mergeReleaseIntoManifest(step1, makeRelease("2.0.1-beta.1"));
  assert.equal(step2.channels.stable.version, "2.0.0");
  assert.equal(step2.channels.beta.version, "2.0.1-beta.1");

  const step3 = mergeReleaseIntoManifest(step2, makeRelease("2.0.1"));
  assert.equal(step3.channels.stable.version, "2.0.1");
  assert.equal(step3.channels.beta.version, "2.0.1");

  const step4 = mergeReleaseIntoManifest(step2, makeRelease("2.0.0"));
  assert.equal(step4.channels.stable.version, "2.0.0");
  assert.equal(step4.channels.beta.version, "2.0.1-beta.1");

  const step5 = mergeReleaseIntoManifest(step3, makeRelease("2.0.0"));
  assert.equal(step5.channels.stable.version, "2.0.1");
  assert.equal(step5.channels.beta.version, "2.0.1");
});

test("只有不低于当前稳定版的正式版才推进 latest 固定直链通道", () => {
  assert.equal(shouldAdvanceStableLatest("2.0.0", null), true);
  assert.equal(shouldAdvanceStableLatest("2.0.0", "2.0.0"), true);
  assert.equal(shouldAdvanceStableLatest("2.1.0", "2.0.0"), true);
  assert.equal(shouldAdvanceStableLatest("2.0.1", "2.1.0"), false);
  assert.equal(shouldAdvanceStableLatest("2.2.0-beta.1", "2.1.0"), false);
});

test("下载地址优先 CNB 国内直链，其次 GitHub 兜底", () => {
  const urls = buildAssetUrls({ tag: "v2.0.0", filename: "SayIt_2.0.0_x64-setup.exe", includeCnb: true });
  assert.deepEqual(urls, [
    "https://cnb.cool/henjicc/say-it/-/releases/download/v2.0.0/SayIt_2.0.0_x64-setup.exe",
    "https://github.com/henjicc/say-it/releases/download/v2.0.0/SayIt_2.0.0_x64-setup.exe",
  ]);
});

test("更新清单 Ed25519 签名可被公钥验过，篡改正文即失败", () => {
  const { publicKey, privateKey } = crypto.generateKeyPairSync("ed25519");
  const pem = privateKey.export({ type: "pkcs8", format: "pem" });
  const spki = publicKey.export({ type: "spki", format: "der" });
  const pubBase64 = spki.subarray(spki.length - 32).toString("base64");

  const payload = mergeReleaseIntoManifest(null, makeRelease("2.0.0"), "2026-12-06T00:00:00.000Z");
  const signed = signManifestPayload(payload, pem);
  const verified = verifySignedManifest(signed, pubBase64);
  assert.deepEqual(verified, payload);

  const tampered = { ...signed, payload: signed.payload.replace("2.0.0", "2.0.9") };
  assert.throws(() => verifySignedManifest(tampered, pubBase64), /签名验证失败/);
});

test("CNB 清理策略保留清单、固定最新通道、最近两个正式版和最近两个测试版", () => {
  const releases = [
    { id: "m", tag_name: "update-manifest", prerelease: true },
    { id: "l", tag_name: LATEST_TAG, prerelease: false },
    { id: "s3", tag_name: "v2.2.0", prerelease: false },
    { id: "s2", tag_name: "v2.1.0", prerelease: false },
    { id: "s1", tag_name: "v2.0.0", prerelease: false },
    { id: "b3", tag_name: "v2.3.0-beta.3", prerelease: true },
    { id: "b2", tag_name: "v2.3.0-beta.2", prerelease: true },
    { id: "b1", tag_name: "v2.3.0-beta.1", prerelease: true },
  ];
  const manifest = {
    channels: {
      stable: { tag: "v2.2.0" },
      beta: { tag: "v2.3.0-beta.3" },
    },
  };
  const pruned = selectCnbReleasesToPrune(releases, manifest, { keepStable: 2, keepBeta: 2 });
  assert.deepEqual(
    pruned.map((item) => item.id).sort(),
    ["b1", "s1"],
  );
});

test("官网 latest.js 仅取 stable 通道并优先带版本号的 CNB 与 GitHub 直链", () => {
  const payload = {
    channels: {
      stable: {
        version: "2.0.1",
        tag: "v2.0.1",
        assets: {
          "windows-x86_64": {
            urls: buildAssetUrls({ tag: "v2.0.1", filename: "SayIt_2.0.1_x64-setup.exe", includeCnb: true }),
          },
          "macos-aarch64": {
            urls: buildAssetUrls({ tag: "v2.0.1", filename: "SayIt_2.0.1_arm64.dmg", includeCnb: true }),
          },
        },
      },
      beta: {
        version: "2.1.0-beta.1",
        tag: "v2.1.0-beta.1",
        assets: {},
      },
    },
  };
  const script = buildSiteLatestScript(payload);
  assert.ok(script?.startsWith("window.__sayitLatestRelease&&window.__sayitLatestRelease("));
  const jsonText = script.trim().slice("window.__sayitLatestRelease&&window.__sayitLatestRelease(".length, -2);
  const parsed = JSON.parse(jsonText);
  assert.equal(parsed.version, "2.0.1");
  assert.equal(
    parsed.links.windows.primaryUrl,
    "https://cnb.cool/henjicc/say-it/-/releases/download/v2.0.1/SayIt_2.0.1_x64-setup.exe",
  );
  assert.equal(
    parsed.links.macArm.githubUrl,
    "https://github.com/henjicc/say-it/releases/download/v2.0.1/SayIt_2.0.1_arm64.dmg",
  );
  const fallbackScript = buildSiteLatestScript({
    channels: {
      stable: { version: "2.0.1", tag: "v2.0.1", assets: {} },
      beta: null,
    },
  });
  const fallbackParsed = JSON.parse(
    fallbackScript.trim().slice("window.__sayitLatestRelease&&window.__sayitLatestRelease(".length, -2),
  );
  assert.equal(
    fallbackParsed.links.windows.githubUrl,
    "https://github.com/henjicc/say-it/releases/latest/download/SayIt-x64-setup.exe",
  );
  assert.equal(
    fallbackParsed.links.macArm.githubUrl,
    "https://github.com/henjicc/say-it/releases/latest/download/SayIt-arm64.dmg",
  );
  assert.equal(buildSiteLatestScript({ channels: { stable: null, beta: payload.channels.beta } }), null);
});
