import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { Readable, Transform } from "node:stream";
import { pipeline } from "node:stream/promises";
import { pathToFileURL } from "node:url";

const SHA256_RE = /^[a-f0-9]{64}$/;
const COMMIT_SHA_RE = /^[a-f0-9]{40}$/;
const HTTPS_URL_RE = /^https:\/\/[^\s]+$/;
const SAFE_SEGMENT_RE = /^[A-Za-z0-9._-]+$/;

const REQUIRED_COMPONENTS = ["tsfShell", "librime", "dictionary"];

export const DEFAULT_MANIFEST_REL = "ime-packs/windows-ime.json";
export const DEFAULT_CACHE_REL = path.join(".local", "ime-assets");
export const DEFAULT_FETCH_TIMEOUT_MS = 60_000;

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

/** 校验文件名与版本目录名为安全单段路径，显式拒绝 `.`、`..` 及任何路径分隔符。 */
export function isSafePathSegment(value) {
  return (
    typeof value === "string"
    && value.length > 0
    && value !== "."
    && value !== ".."
    && SAFE_SEGMENT_RE.test(value)
  );
}

/** 校验目标路径严格落在基目录子树内，防止符号或相对片段逃逸。 */
export function assertPathWithinDir(baseDir, candidatePath) {
  const resolvedBase = path.resolve(baseDir);
  const resolvedTarget = path.resolve(candidatePath);
  const rel = path.relative(resolvedBase, resolvedTarget);
  assert(
    rel.length > 0 && !rel.startsWith("..") && !path.isAbsolute(rel),
    `目标路径越出缓存目录范围：${candidatePath}`,
  );
  return resolvedTarget;
}

function componentRepoUrl(comp) {
  return comp?.sourceRepo || comp?.upstreamRepo;
}

/**
 * 校验 `ime-packs/windows-ime.json` 结构、SHA256、上游源码仓库与 Commit 溯源。
 * 保证每个需要分发的外部二进制和词库都有确定且可复现的版本与校验值。
 */
export function validateImeManifest(manifest) {
  assert(manifest && typeof manifest === "object", "IME 清单必须是 JSON 对象");
  assert(manifest.schemaVersion === 1, `不支持的 IME 清单 schemaVersion：${manifest.schemaVersion}`);
  assert(manifest.platform === "windows", `IME 清单 platform 必须为 windows，收到：${manifest.platform}`);
  assert(manifest.components && typeof manifest.components === "object", "IME 清单缺少 components 字段");

  const entries = [];
  for (const key of REQUIRED_COMPONENTS) {
    const comp = manifest.components[key];
    assert(comp && typeof comp === "object", `IME 清单缺少必需组件：${key}`);
    assert(typeof comp.id === "string" && comp.id.trim().length > 0, `组件 ${key} 缺少 id`);
    assert(comp.status === "ready", `组件 ${key} 状态必须为 ready，收到：${comp.status}`);
    assert(typeof comp.license === "string" && comp.license.trim().length > 0, `组件 ${key} 缺少 license`);
    assert(
      isSafePathSegment(comp.version),
      `组件 ${key} 的 version 必须是安全单段名称：${comp.version}`,
    );
    assert(
      typeof comp.sourceCommit === "string" && COMMIT_SHA_RE.test(comp.sourceCommit),
      `组件 ${key} 的 sourceCommit 必须是 40 位十六进制 Commit SHA：${comp.sourceCommit}`,
    );

    const repoUrl = componentRepoUrl(comp);
    assert(
      typeof repoUrl === "string" && HTTPS_URL_RE.test(repoUrl),
      `组件 ${key} 缺少有效的 https 源码仓库地址`,
    );
    if (key === "tsfShell") {
      assert(
        typeof comp.upstreamRepo === "string" && HTTPS_URL_RE.test(comp.upstreamRepo),
        "tsfShell 必须声明有效的 upstreamRepo",
      );
      assert(
        typeof comp.upstreamCommit === "string" && COMMIT_SHA_RE.test(comp.upstreamCommit),
        `tsfShell 的 upstreamCommit 必须是 40 位十六进制 Commit SHA：${comp.upstreamCommit}`,
      );
      assert(
        typeof comp.sourceRepo === "string" && HTTPS_URL_RE.test(comp.sourceRepo),
        "tsfShell 必须声明独立的 sourceRepo",
      );
    }

    assert(Array.isArray(comp.files) && comp.files.length > 0, `组件 ${key} 缺少 files 列表`);
    for (const file of comp.files) {
      assert(file && typeof file === "object", `组件 ${key} 包含非法文件项`);
      assert(typeof file.arch === "string" && file.arch.trim().length > 0, `组件 ${key} 文件项缺少 arch`);
      assert(
        isSafePathSegment(file.filename),
        `组件 ${key} 文件名不合法（禁止路径分隔符、. 或 ..）：${file.filename}`,
      );
      assert(typeof file.url === "string" && HTTPS_URL_RE.test(file.url), `组件 ${key}/${file.filename} 缺少有效 https 下载地址`);
      assert(
        typeof file.sha256 === "string" && SHA256_RE.test(file.sha256),
        `组件 ${key}/${file.filename} 的 sha256 必须是 64 位小写十六进制`,
      );
      assert(
        Number.isInteger(file.size) && file.size > 0,
        `组件 ${key}/${file.filename} 的 size 必须是正整数`,
      );
      entries.push({ component: key, version: comp.version, ...file });
    }

    if (key === "tsfShell") {
      const archs = new Set(comp.files.map((item) => item.arch));
      assert(archs.has("x64") && archs.has("x86"), "tsfShell 必须同时包含 x64 与 x86 两个架构的 DLL");
    }
    if (key === "librime") {
      const x64 = comp.files.find((item) => item.arch === "x64");
      assert(x64, "librime 必须包含 x64 资产");
      assert(
        typeof x64.extractTarget === "string" && x64.extractTarget.endsWith("rime.dll"),
        "librime x64 资产必须指定指向 rime.dll 的 extractTarget",
      );
    }
  }

  return entries;
}

/**
 * 核验主仓库与发版内置许可目录中 GPL-3.0、Weasel 与 librime 许可文件及 Commit 溯源完整性。
 */
export function verifyImeLicenses(repoRoot, manifest) {
  const rootLicensePath = path.join(repoRoot, "LICENSE");
  assert(fs.existsSync(rootLicensePath), "缺少根目录 LICENSE 文件");
  const rootLicense = fs.readFileSync(rootLicensePath, "utf8");
  assert(
    /GNU GENERAL PUBLIC LICENSE/i.test(rootLicense) && /Version 3/i.test(rootLicense),
    "根目录 LICENSE 必须为 GNU General Public License v3",
  );

  const licensesDir = path.join(repoRoot, "src-tauri", "resources", "licenses");
  const requiredFiles = [
    "GPL-3.0.txt",
    "LIBRIME_BSD-3-Clause.txt",
    "WEASEL_AND_IME_NOTICES.txt",
  ];
  for (const filename of requiredFiles) {
    const fullPath = path.join(licensesDir, filename);
    assert(fs.existsSync(fullPath), `缺少发版许可文件：src-tauri/resources/licenses/${filename}`);
    const content = fs.readFileSync(fullPath, "utf8").trim();
    assert(content.length > 0, `发版许可文件为空：src-tauri/resources/licenses/${filename}`);
  }

  const gplText = fs.readFileSync(path.join(licensesDir, "GPL-3.0.txt"), "utf8");
  assert(
    /GNU GENERAL PUBLIC LICENSE/i.test(gplText) && /Version 3/i.test(gplText),
    "src-tauri/resources/licenses/GPL-3.0.txt 内容不符合 GPL-3.0",
  );

  const librimeText = fs.readFileSync(path.join(licensesDir, "LIBRIME_BSD-3-Clause.txt"), "utf8");
  assert(
    /Redistribution and use in source and binary forms/i.test(librimeText),
    "src-tauri/resources/licenses/LIBRIME_BSD-3-Clause.txt 内容不符合 BSD-3-Clause",
  );

  const notices = fs.readFileSync(path.join(licensesDir, "WEASEL_AND_IME_NOTICES.txt"), "utf8");
  const { tsfShell, librime, dictionary } = manifest.components;
  const requiredTokens = [
    ["tsfShell.upstreamRepo", tsfShell.upstreamRepo],
    ["tsfShell.upstreamCommit", tsfShell.upstreamCommit],
    ["tsfShell.sourceRepo", tsfShell.sourceRepo],
    ["tsfShell.sourceCommit", tsfShell.sourceCommit],
    ["librime.repo", componentRepoUrl(librime)],
    ["librime.sourceCommit", librime.sourceCommit],
    ["dictionary.repo", componentRepoUrl(dictionary)],
    ["dictionary.sourceCommit", dictionary.sourceCommit],
  ];
  for (const [label, token] of requiredTokens) {
    assert(
      typeof token === "string" && token.length > 0 && notices.includes(token),
      `WEASEL_AND_IME_NOTICES.txt 缺少 ${label} 溯源信息：${token}`,
    );
  }
}

export function verifyImeManifestAndLicenses(repoRoot, manifestRel = DEFAULT_MANIFEST_REL) {
  const manifestPath = path.join(repoRoot, manifestRel);
  assert(fs.existsSync(manifestPath), `找不到 IME 清单文件：${manifestRel}`);
  const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
  const entries = validateImeManifest(manifest);
  verifyImeLicenses(repoRoot, manifest);
  return { manifest, entries };
}

export async function verifyFileSha256(filePath, expectedSha256, expectedSize) {
  const stat = await fs.promises.stat(filePath);
  if (typeof expectedSize === "number" && stat.size !== expectedSize) {
    return {
      ok: false,
      reason: `文件大小不匹配：期望 ${expectedSize} 字节，实际 ${stat.size} 字节`,
    };
  }
  const hash = crypto.createHash("sha256");
  await new Promise((resolve, reject) => {
    const stream = fs.createReadStream(filePath);
    stream.on("data", (chunk) => hash.update(chunk));
    stream.on("error", reject);
    stream.on("end", resolve);
  });
  const actual = hash.digest("hex");
  if (actual !== expectedSha256.toLowerCase()) {
    return {
      ok: false,
      reason: `SHA256 校验失败：期望 ${expectedSha256}，实际 ${actual}`,
    };
  }
  return { ok: true, sha256: actual, size: stat.size };
}

export function resolveCacheDir(repoRoot, customOutDir) {
  return customOutDir ? path.resolve(repoRoot, customOutDir) : path.join(repoRoot, DEFAULT_CACHE_REL);
}

function createByteLimitTransform(maxBytes, filename, controller) {
  let written = 0;
  return new Transform({
    transform(chunk, _encoding, callback) {
      written += chunk.length;
      if (written > maxBytes) {
        const err = new Error(`${filename} 下载体积超过声明上限（上限 ${maxBytes} 字节），已中止写入`);
        controller.abort(err);
        callback(err);
        return;
      }
      callback(null, chunk);
    },
  });
}

/**
 * 校验清单并按需拉取输入法资产至 `.local/ime-assets/`（绝不向受跟踪目录落盘大二进制）。
 */
export async function fetchImeAssets({
  repoRoot = process.cwd(),
  manifestRel = DEFAULT_MANIFEST_REL,
  outDir,
  verifyOnly = false,
  fetchImpl = globalThis.fetch,
  timeoutMs = DEFAULT_FETCH_TIMEOUT_MS,
} = {}) {
  const { manifest, entries } = verifyImeManifestAndLicenses(repoRoot, manifestRel);
  if (verifyOnly) {
    return { manifest, entries, downloaded: [], reused: [] };
  }

  assert(typeof fetchImpl === "function", "当前运行环境不支持 fetch");
  const cacheDir = resolveCacheDir(repoRoot, outDir);
  const downloaded = [];
  const reused = [];

  for (const entry of entries) {
    const targetDir = assertPathWithinDir(cacheDir, path.join(cacheDir, entry.component, entry.version));
    const targetPath = assertPathWithinDir(cacheDir, path.join(targetDir, entry.filename));
    await fs.promises.mkdir(targetDir, { recursive: true });

    if (fs.existsSync(targetPath)) {
      const existing = await verifyFileSha256(targetPath, entry.sha256, entry.size);
      if (existing.ok) {
        reused.push(targetPath);
        continue;
      }
      await fs.promises.rm(targetPath, { force: true });
    }

    const partPath = assertPathWithinDir(cacheDir, `${targetPath}.part`);
    await fs.promises.rm(partPath, { force: true });
    const controller = new AbortController();
    const timer = timeoutMs > 0
      ? setTimeout(() => {
        controller.abort(new Error(`下载 ${entry.filename} 超时（超过 ${timeoutMs} ms）`));
      }, timeoutMs)
      : null;

    try {
      const response = await fetchImpl(entry.url, { signal: controller.signal });
      if (typeof response.url === "string" && response.url.length > 0 && !response.url.startsWith("https://")) {
        throw new Error(`下载 ${entry.filename} 被重定向到非 HTTPS 地址：${response.url}`);
      }
      if (!response.ok || !response.body) {
        throw new Error(`下载 ${entry.filename} 失败：HTTP ${response.status}`);
      }
      const readable = typeof response.body.getReader === "function"
        ? Readable.fromWeb(response.body)
        : response.body;
      const limiter = createByteLimitTransform(entry.size, entry.filename, controller);
      await pipeline(readable, limiter, fs.createWriteStream(partPath), { signal: controller.signal });
      const check = await verifyFileSha256(partPath, entry.sha256, entry.size);
      if (!check.ok) {
        throw new Error(`${entry.filename} ${check.reason}`);
      }
      await fs.promises.rename(partPath, targetPath);
      downloaded.push(targetPath);
    } catch (error) {
      await fs.promises.rm(partPath, { force: true });
      if (controller.signal.aborted && controller.signal.reason instanceof Error) {
        throw controller.signal.reason;
      }
      throw error;
    } finally {
      if (timer) clearTimeout(timer);
    }
  }

  return { manifest, entries, downloaded, reused };
}

function parseCliArgs(argv) {
  let verifyOnly = false;
  let outDir;
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--verify-manifest") {
      verifyOnly = true;
    } else if (arg === "--out") {
      outDir = argv[i + 1];
      if (!outDir) throw new Error("--out 需要提供目标目录路径");
      i += 1;
    } else {
      throw new Error(`未知参数：${arg}`);
    }
  }
  return { verifyOnly, outDir };
}

async function main() {
  const { verifyOnly, outDir } = parseCliArgs(process.argv.slice(2));
  const result = await fetchImeAssets({
    repoRoot: process.cwd(),
    verifyOnly,
    outDir,
  });
  if (verifyOnly) {
    process.stdout.write(
      `IME 清单与许可校验通过：${result.entries.length} 个文件（TSF ${result.manifest.components.tsfShell.version} / librime ${result.manifest.components.librime.version} / 词库 ${result.manifest.components.dictionary.version}）\n`,
    );
    return;
  }
  process.stdout.write(
    `IME 资产准备完成：新下载 ${result.downloaded.length} 个，复用缓存 ${result.reused.length} 个\n`,
  );
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  });
}
