import crypto from "node:crypto";

export const UPDATER_FORMAT_VERSION = 1;
export const UPDATER_KEY_ID = "henjicc-sayit-updater-v1";
export const UPDATER_PUBLIC_KEY_BASE64 = "iO29iBDxg1JKC8L5At9Y953MrChEX0sSjdaLZFILUIk=";
export const GITHUB_REPO = "henjicc/say-it";
export const CNB_REPO = "henjicc/say-it";
export const MANIFEST_TAG = "update-manifest";
export const MANIFEST_FILENAME = "update.json";
export const SITE_LATEST_FILENAME = "latest.js";
export const LATEST_TAG = "latest";
export const STABLE_ALIAS_FILENAMES = Object.freeze({
  "windows-x86_64": "SayIt-x64-setup.exe",
  "macos-aarch64": "SayIt-arm64.dmg",
});

const SEMVER_RE = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/;

export function parseSemver(version) {
  const match = SEMVER_RE.exec(String(version ?? "").trim());
  if (!match) {
    throw new Error(`非法版本号：${version}`);
  }
  const prerelease = match[4]
    ? match[4].split(".").map((part) => (/^\d+$/.test(part) ? Number(part) : part))
    : [];
  return {
    major: Number(match[1]),
    minor: Number(match[2]),
    patch: Number(match[3]),
    prerelease,
  };
}

export function isPrerelease(version) {
  return parseSemver(version).prerelease.length > 0;
}

export function shouldAdvanceStableLatest(version, currentStableVersion = null) {
  if (isPrerelease(version)) return false;
  if (!currentStableVersion) return true;
  try {
    return compareSemver(version, currentStableVersion) >= 0;
  } catch {
    return true;
  }
}

export function compareSemver(left, right) {
  const a = parseSemver(left);
  const b = parseSemver(right);
  for (const key of ["major", "minor", "patch"]) {
    if (a[key] !== b[key]) return a[key] < b[key] ? -1 : 1;
  }
  const aPre = a.prerelease;
  const bPre = b.prerelease;
  if (aPre.length === 0 && bPre.length === 0) return 0;
  if (aPre.length === 0) return 1;
  if (bPre.length === 0) return -1;
  const len = Math.max(aPre.length, bPre.length);
  for (let i = 0; i < len; i += 1) {
    if (i >= aPre.length) return -1;
    if (i >= bPre.length) return 1;
    const x = aPre[i];
    const y = bPre[i];
    if (x === y) continue;
    const xNum = typeof x === "number";
    const yNum = typeof y === "number";
    if (xNum && yNum) return x < y ? -1 : 1;
    if (xNum !== yNum) return xNum ? -1 : 1;
    return x < y ? -1 : 1;
  }
  return 0;
}

export function buildAssetUrls({ tag, filename, includeCnb = true, githubRepo = GITHUB_REPO, cnbRepo = CNB_REPO }) {
  const encodedTag = encodeURIComponent(tag);
  const encodedFile = encodeURIComponent(filename);
  const urls = [];
  if (includeCnb) {
    urls.push(`https://cnb.cool/${cnbRepo}/-/releases/download/${encodedTag}/${encodedFile}`);
  }
  urls.push(`https://github.com/${githubRepo}/releases/download/${encodedTag}/${encodedFile}`);
  return urls;
}

export function mergeReleaseIntoManifest(previousPayload, releaseEntry, generatedAt = new Date().toISOString()) {
  const prevChannels = previousPayload?.channels && typeof previousPayload.channels === "object"
    ? previousPayload.channels
    : {};
  const nextChannels = {
    stable: prevChannels.stable ?? null,
    beta: prevChannels.beta ?? null,
  };

  if (releaseEntry.prerelease) {
    nextChannels.beta = releaseEntry;
  } else {
    if (!nextChannels.stable || compareSemver(releaseEntry.version, nextChannels.stable.version) >= 0) {
      nextChannels.stable = releaseEntry;
    }
    if (!nextChannels.beta || compareSemver(releaseEntry.version, nextChannels.beta.version) >= 0) {
      nextChannels.beta = releaseEntry;
    }
  }

  return {
    formatVersion: UPDATER_FORMAT_VERSION,
    generatedAt,
    channels: nextChannels,
  };
}

export function signManifestPayload(payloadObject, privateKeyPem, keyId = UPDATER_KEY_ID) {
  const payload = JSON.stringify(payloadObject);
  const signature = crypto
    .sign(null, Buffer.from(payload, "utf8"), crypto.createPrivateKey(privateKeyPem))
    .toString("base64");
  return {
    formatVersion: UPDATER_FORMAT_VERSION,
    keyId,
    payload,
    signature,
  };
}

export function verifySignedManifest(envelope, publicKeyBase64 = UPDATER_PUBLIC_KEY_BASE64, expectedKeyId = UPDATER_KEY_ID) {
  if (!envelope || typeof envelope !== "object") {
    throw new Error("更新清单格式无效");
  }
  if (envelope.formatVersion !== UPDATER_FORMAT_VERSION) {
    throw new Error(`不支持的更新清单格式版本：${envelope.formatVersion}`);
  }
  if (envelope.keyId !== expectedKeyId) {
    throw new Error(`不受信任的更新清单签名密钥：${envelope.keyId}`);
  }
  if (typeof envelope.payload !== "string" || typeof envelope.signature !== "string") {
    throw new Error("更新清单缺少正文或签名");
  }
  const spkiPrefix = Buffer.from("302a300506032b6570032100", "hex");
  const rawPub = Buffer.from(publicKeyBase64, "base64");
  if (rawPub.length !== 32) {
    throw new Error("Ed25519 公钥长度无效");
  }
  const publicKey = crypto.createPublicKey({
    key: Buffer.concat([spkiPrefix, rawPub]),
    format: "der",
    type: "spki",
  });
  const ok = crypto.verify(
    null,
    Buffer.from(envelope.payload, "utf8"),
    publicKey,
    Buffer.from(envelope.signature, "base64"),
  );
  if (!ok) {
    throw new Error("更新清单签名验证失败");
  }
  const parsed = JSON.parse(envelope.payload);
  if (!parsed || typeof parsed !== "object" || parsed.formatVersion !== UPDATER_FORMAT_VERSION) {
    throw new Error(`不支持的更新清单正文版本：${parsed?.formatVersion}`);
  }
  return parsed;
}

/**
 * 生成供官网通过 `<script>` 直接从 CNB 国内读取的最新正式版元数据脚本（JSONP，无 CORS Origin 拦截）。
 * 仅使用 `channels.stable`，发布测试版不会覆盖官网稳定版下载指向。
 */
export function buildSiteLatestScript(
  manifestPayload,
  { githubRepo = GITHUB_REPO, cnbRepo = CNB_REPO } = {},
) {
  const stable = manifestPayload?.channels?.stable;
  if (!stable || typeof stable.version !== "string" || !stable.assets || typeof stable.assets !== "object") {
    return null;
  }
  const version = stable.version.trim();
  if (!version) return null;
  const pickLink = (platform) => {
    const urls = Array.isArray(stable.assets?.[platform]?.urls) ? stable.assets[platform].urls : [];
    const primaryUrl = urls.find((url) => typeof url === "string" && url.startsWith(`https://cnb.cool/${cnbRepo}/-/releases/download/`))
      || `https://cnb.cool/${cnbRepo}/-/releases/download/${LATEST_TAG}/${STABLE_ALIAS_FILENAMES[platform]}`;
    const githubUrl = urls.find((url) => typeof url === "string" && url.startsWith(`https://github.com/${githubRepo}/releases/download/`))
      || `https://github.com/${githubRepo}/releases/latest/download/${STABLE_ALIAS_FILENAMES[platform]}`;
    return { primaryUrl, githubUrl };
  };
  const payload = {
    version,
    links: {
      windows: pickLink("windows-x86_64"),
      macArm: pickLink("macos-aarch64"),
    },
  };
  const json = JSON.stringify(payload).replace(/</g, "\\u003c");
  return `window.__sayitLatestRelease&&window.__sayitLatestRelease(${json});\n`;
}

/**
 * 规划 CNB 仓库需要清理的历史 Release：
 * 始终保留 `update-manifest`、`latest` 固定直链通道、最新的 `keepStable` 个正式版和最新的 `keepBeta` 个测试版，
 * 以及当前 manifest 正在引用的任意 tag，其余旧 Release 返回待删除。
 */
export function selectCnbReleasesToPrune(releases, manifestPayload, { keepStable = 2, keepBeta = 2 } = {}) {
  const protectedTags = new Set([MANIFEST_TAG, LATEST_TAG]);
  if (manifestPayload?.channels?.stable?.tag) {
    protectedTags.add(manifestPayload.channels.stable.tag);
  }
  if (manifestPayload?.channels?.beta?.tag) {
    protectedTags.add(manifestPayload.channels.beta.tag);
  }

  const versioned = [];
  for (const rel of releases) {
    const tag = String(rel.tag_name ?? "");
    if (!tag || tag === MANIFEST_TAG || tag === LATEST_TAG) continue;
    const match = /^v(.+)$/.exec(tag);
    if (!match) continue;
    try {
      parseSemver(match[1]);
      versioned.push({
        release: rel,
        tag,
        version: match[1],
        prerelease: isPrerelease(match[1]) || Boolean(rel.prerelease),
      });
    } catch {
      // 非语义化 tag 不自动清理，避免误删手动创建的记录。
    }
  }

  const byVersionDesc = (a, b) => compareSemver(b.version, a.version);
  const stables = versioned.filter((item) => !item.prerelease).sort(byVersionDesc);
  const betas = versioned.filter((item) => item.prerelease).sort(byVersionDesc);

  const keepTags = new Set(protectedTags);
  for (const item of stables.slice(0, keepStable)) keepTags.add(item.tag);
  for (const item of betas.slice(0, keepBeta)) keepTags.add(item.tag);

  return versioned
    .filter((item) => !keepTags.has(item.tag))
    .map((item) => item.release);
}
