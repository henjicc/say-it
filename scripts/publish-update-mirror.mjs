import crypto from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

import { extractReleaseNotesBody } from "./release-notes.mjs";
import {
  CNB_REPO,
  GITHUB_REPO,
  LATEST_TAG,
  MANIFEST_FILENAME,
  MANIFEST_TAG,
  SITE_LATEST_FILENAME,
  STABLE_ALIAS_FILENAMES,
  buildAssetUrls,
  buildSiteLatestScript,
  isPrerelease,
  mergeReleaseIntoManifest,
  selectCnbReleasesToPrune,
  shouldAdvanceStableLatest,
  signManifestPayload,
  verifySignedManifest,
} from "./updater-manifest.mjs";

const CNB_API = "https://api.cnb.cool";

function sha256File(filePath) {
  const hash = crypto.createHash("sha256");
  const fd = fs.openSync(filePath, "r");
  try {
    const buffer = Buffer.allocUnsafe(1024 * 1024);
    while (true) {
      const read = fs.readSync(fd, buffer, 0, buffer.length, null);
      if (read === 0) break;
      hash.update(buffer.subarray(0, read));
    }
  } finally {
    fs.closeSync(fd);
  }
  return hash.digest("hex");
}

function resolvePlatformKey(filename, version) {
  const prefix = `SayIt_${version}_`;
  if (!filename.startsWith(prefix)) return null;
  const suffix = filename.slice(prefix.length).toLowerCase();
  if (suffix === "x64-setup.exe") return "windows-x86_64";
  if (suffix === "arm64.dmg") return "macos-aarch64";
  return null;
}

async function loadExistingManifestPayload() {
  const candidates = [
    `https://github.com/${GITHUB_REPO}/releases/download/${MANIFEST_TAG}/${MANIFEST_FILENAME}`,
    `https://cnb.cool/${CNB_REPO}/-/releases/download/${MANIFEST_TAG}/${MANIFEST_FILENAME}`,
  ];
  let notFoundCount = 0;
  const failures = [];
  const validPayloads = [];

  for (const url of candidates) {
    let res;
    try {
      res = await fetch(url, {
        headers: { "User-Agent": "SayIt-Release-Publisher" },
        redirect: "follow",
        signal: AbortSignal.timeout(30_000),
      });
    } catch (error) {
      failures.push(`${url}: ${error.message}`);
      continue;
    }
    if (res.status === 404) {
      notFoundCount += 1;
      continue;
    }
    if (!res.ok) {
      failures.push(`${url}: HTTP ${res.status}`);
      continue;
    }
    try {
      const envelope = await res.json();
      validPayloads.push(verifySignedManifest(envelope));
    } catch (error) {
      failures.push(`${url}: ${error.message}`);
    }
  }

  if (validPayloads.length > 0) {
    validPayloads.sort(
      (a, b) => (Date.parse(b.generatedAt || "") || 0) - (Date.parse(a.generatedAt || "") || 0),
    );
    return validPayloads[0];
  }

  // 仅当两端都明确返回 404（首次发布尚未创建清单）时才从空清单起步；
  // 遇到瞬时 5xx、网络异常或验签失败必须中止，避免覆盖清空另一通道记录。
  if (notFoundCount === candidates.length) {
    return null;
  }
  throw new Error(`无法读取现有更新清单，已中止发布以避免覆盖另一通道（${failures.join("；")}）`);
}

function assertTrustedCnbUrl(rawUrl, { requireCnbHost = true } = {}) {
  const parsed = new URL(rawUrl);
  if (parsed.protocol !== "https:") {
    throw new Error(`拒绝访问非 HTTPS 地址：${rawUrl}`);
  }
  const host = parsed.hostname.toLowerCase();
  if (requireCnbHost && host !== "api.cnb.cool" && !host.endsWith(".cnb.cool")) {
    throw new Error(`拒绝向非受信任 CNB 域名发送令牌：${host}`);
  }
  return parsed.toString();
}

async function cnbRequest(token, endpoint, { method = "GET", body = undefined, accept = "application/vnd.cnb.api+json", timeoutMs = 60_000 } = {}) {
  const url = assertTrustedCnbUrl(endpoint.startsWith("http") ? endpoint : `${CNB_API}${endpoint}`);
  const headers = {
    Authorization: `Bearer ${token}`,
    Accept: accept,
  };
  let payload;
  if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    payload = JSON.stringify(body);
  }
  const res = await fetch(url, { method, headers, body: payload, signal: AbortSignal.timeout(timeoutMs) });
  const text = await res.text();
  if (!res.ok) {
    throw new Error(`CNB API ${method} ${url} 失败 (${res.status}): ${text}`);
  }
  return text ? JSON.parse(text) : null;
}

async function cnbFindReleaseByTag(token, tag) {
  const url = `${CNB_API}/${CNB_REPO}/-/releases/tags/${encodeURIComponent(tag)}`;
  const res = await fetch(url, {
    headers: {
      Authorization: `Bearer ${token}`,
      Accept: "application/vnd.cnb.api+json",
    },
    signal: AbortSignal.timeout(30_000),
  });
  if (res.status === 404) return null;
  const text = await res.text();
  if (!res.ok) {
    throw new Error(`查询 CNB Release ${tag} 失败 (${res.status}): ${text}`);
  }
  return text ? JSON.parse(text) : null;
}

async function cnbUploadAsset(token, releaseId, filePath, assetName) {
  const buffer = fs.readFileSync(filePath);
  const uploadInfo = await cnbRequest(
    token,
    `/${CNB_REPO}/-/releases/${encodeURIComponent(releaseId)}/asset-upload-url`,
    {
      method: "POST",
      body: {
        asset_name: assetName,
        size: buffer.length,
        overwrite: true,
        ttl: 0,
      },
    },
  );
  if (!uploadInfo?.upload_url || !uploadInfo?.verify_url) {
    throw new Error(`CNB 未返回有效的上传地址：${JSON.stringify(uploadInfo)}`);
  }
  const uploadUrl = assertTrustedCnbUrl(uploadInfo.upload_url, { requireCnbHost: false });
  const putRes = await fetch(uploadUrl, {
    method: "PUT",
    headers: {
      "Content-Type": "application/octet-stream",
      "Content-Length": String(buffer.length),
    },
    body: buffer,
    signal: AbortSignal.timeout(300_000),
  });
  if (!putRes.ok) {
    const errText = await putRes.text().catch(() => "");
    throw new Error(`上传附件 ${assetName} 到 CNB 存储失败 (${putRes.status}): ${errText}`);
  }
  await cnbRequest(token, uploadInfo.verify_url, { method: "POST" });
}

async function syncToCnb({
  token,
  tag,
  version,
  prerelease,
  updateLatestAlias,
  releaseNotesFull,
  assets,
  manifestFile,
  siteLatestFile,
  manifestPayload,
}) {
  let targetRelease = await cnbFindReleaseByTag(token, tag);
  if (!targetRelease?.id) {
    // CNB 仓库仅作安装包下载镜像，不同步 GitHub 提交历史，必须绑定 CNB 自身 main 分支而非 GITHUB_SHA。
    targetRelease = await cnbRequest(token, `/${CNB_REPO}/-/releases`, {
      method: "POST",
      body: {
        tag_name: tag,
        target_commitish: "main",
        name: `说吧! v${version}`,
        body: releaseNotesFull,
        draft: false,
        prerelease,
        make_latest: updateLatestAlias ? "true" : "false",
      },
    });
  }
  for (const asset of assets) {
    console.log(`[CNB] 上传安装包：${asset.filename} (${asset.sizeBytes} bytes)`);
    await cnbUploadAsset(token, targetRelease.id, asset.filePath, asset.filename);
  }

  if (updateLatestAlias) {
    let latestRelease = await cnbFindReleaseByTag(token, LATEST_TAG);
    if (!latestRelease?.id) {
      latestRelease = await cnbRequest(token, `/${CNB_REPO}/-/releases`, {
        method: "POST",
        body: {
          tag_name: LATEST_TAG,
          target_commitish: "main",
          name: "最新正式版固定下载通道",
          body: "供官网与固定下载链接使用的最新正式版安装包镜像，每次发布正式版时自动覆盖更新。",
          draft: false,
          prerelease: false,
          make_latest: "false",
        },
      });
    }
    for (const asset of assets) {
      const aliasName = STABLE_ALIAS_FILENAMES[asset.platform];
      if (!aliasName) continue;
      console.log(`[CNB] 更新固定直链安装包：${LATEST_TAG}/${aliasName} <- ${asset.filename}`);
      await cnbUploadAsset(token, latestRelease.id, asset.filePath, aliasName);
    }
  }

  let manifestRelease = await cnbFindReleaseByTag(token, MANIFEST_TAG);
  if (!manifestRelease?.id) {
    manifestRelease = await cnbRequest(token, `/${CNB_REPO}/-/releases`, {
      method: "POST",
      body: {
        tag_name: MANIFEST_TAG,
        target_commitish: "main",
        name: "自动更新清单",
        body: "供「说吧!」客户端检查更新使用的签名清单，非软件发行版。",
        draft: false,
        prerelease: true,
        make_latest: "false",
      },
    });
  }
  console.log(`[CNB] 更新签名清单：${MANIFEST_FILENAME}`);
  await cnbUploadAsset(token, manifestRelease.id, manifestFile, MANIFEST_FILENAME);
  if (siteLatestFile && fs.existsSync(siteLatestFile)) {
    console.log(`[CNB] 更新官网最新元数据：${SITE_LATEST_FILENAME}`);
    await cnbUploadAsset(token, manifestRelease.id, siteLatestFile, SITE_LATEST_FILENAME);
  }

  // 清理历史旧版本附件，将 CNB 对象存储占用长期压在低位
  const allReleases = await cnbRequest(token, `/${CNB_REPO}/-/releases?page=1&page_size=100`);
  if (Array.isArray(allReleases)) {
    const toPrune = selectCnbReleasesToPrune(allReleases, manifestPayload, { keepStable: 2, keepBeta: 2 });
    for (const old of toPrune) {
      console.log(`[CNB] 清理历史旧版本：${old.tag_name}`);
      await cnbRequest(token, `/${CNB_REPO}/-/releases/${encodeURIComponent(old.id)}`, { method: "DELETE" });
    }
  }
}

function uploadManifestToGithub(manifestFile) {
  let exists = false;
  try {
    execFileSync("gh", ["release", "view", MANIFEST_TAG], { stdio: "ignore" });
    exists = true;
  } catch {
    exists = false;
  }
  if (!exists) {
    execFileSync(
      "gh",
      [
        "release",
        "create",
        MANIFEST_TAG,
        manifestFile,
        "--title",
        "自动更新清单",
        "--notes",
        "供「说吧!」客户端检查更新使用的签名清单，非软件发行版。",
        "--prerelease",
        "--latest=false",
      ],
      { stdio: "inherit" },
    );
  } else {
    execFileSync("gh", ["release", "upload", MANIFEST_TAG, manifestFile, "--clobber"], {
      stdio: "inherit",
    });
  }
}

async function main() {
  const root = process.cwd();
  const assetsDir = process.argv[2] || path.join(root, "release-assets");
  const releaseNotesFile = process.argv[3];
  const signingKey = process.env.UPDATER_SIGNING_PRIVATE_KEY?.trim();
  const cnbToken = process.env.CNB_TOKEN?.trim() || "";

  if (!signingKey) {
    throw new Error("缺少环境变量 UPDATER_SIGNING_PRIVATE_KEY，无法签署更新清单。");
  }

  const pkg = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8"));
  const version = pkg.version;
  const tag = `v${version}`;
  const prerelease = isPrerelease(version);
  const changelog = fs.readFileSync(path.join(root, "CHANGELOG.md"), "utf8");
  const notesBody = extractReleaseNotesBody(changelog, version);
  const releaseNotesFull = releaseNotesFile && fs.existsSync(releaseNotesFile)
    ? fs.readFileSync(releaseNotesFile, "utf8")
    : notesBody;

  const entries = fs.readdirSync(assetsDir);
  const assets = [];
  const manifestAssets = {};
  for (const filename of entries) {
    const platform = resolvePlatformKey(filename, version);
    if (!platform) continue;
    if (manifestAssets[platform]) {
      throw new Error(`release-assets 存在重复的 ${platform} 安装包：${filename}`);
    }
    const filePath = path.join(assetsDir, filename);
    const stat = fs.statSync(filePath);
    const sha256 = sha256File(filePath);
    assets.push({ platform, filename, filePath, sizeBytes: stat.size, sha256 });
    manifestAssets[platform] = {
      filename,
      sizeBytes: stat.size,
      sha256,
      urls: buildAssetUrls({ tag, filename, includeCnb: Boolean(cnbToken) }),
    };
  }

  for (const requiredPlatform of ["windows-x86_64", "macos-aarch64"]) {
    if (!manifestAssets[requiredPlatform]) {
      throw new Error(`release-assets 缺少 ${requiredPlatform} 对应的安装包。`);
    }
  }

  const previousPayload = await loadExistingManifestPayload();
  const releaseEntry = {
    version,
    tag,
    pubDate: new Date().toISOString(),
    prerelease,
    notes: notesBody,
    releaseUrl: `https://github.com/${GITHUB_REPO}/releases/tag/${encodeURIComponent(tag)}`,
    assets: manifestAssets,
  };
  const nextPayload = mergeReleaseIntoManifest(previousPayload, releaseEntry);
  const signedEnvelope = signManifestPayload(nextPayload, signingKey);
  verifySignedManifest(signedEnvelope);

  const manifestFile = path.join(assetsDir, MANIFEST_FILENAME);
  fs.writeFileSync(manifestFile, `${JSON.stringify(signedEnvelope, null, 2)}\n`, "utf8");

  const siteLatestScript = buildSiteLatestScript(nextPayload);
  const siteLatestFile = siteLatestScript ? path.join(assetsDir, SITE_LATEST_FILENAME) : null;
  if (siteLatestFile && siteLatestScript) {
    fs.writeFileSync(siteLatestFile, siteLatestScript, "utf8");
  }

  const previousStableVersion = previousPayload?.channels?.stable?.version || null;
  const updateLatestAlias = shouldAdvanceStableLatest(version, previousStableVersion);

  if (cnbToken) {
    await syncToCnb({
      token: cnbToken,
      tag,
      version,
      prerelease,
      updateLatestAlias,
      releaseNotesFull,
      assets,
      manifestFile,
      siteLatestFile,
      manifestPayload: nextPayload,
    });
  } else {
    console.warn("未配置 CNB_TOKEN，跳过 CNB 同步，更新清单仅指向 GitHub Releases。");
  }

  console.log(`[GitHub] 更新签名清单：${MANIFEST_TAG}/${MANIFEST_FILENAME}`);
  uploadManifestToGithub(manifestFile);
  console.log(`更新镜像与清单发布完成：${tag}（${prerelease ? "beta" : "stable"}）`);
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
