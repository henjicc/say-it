import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { Readable } from "node:stream";
import test from "node:test";

import {
  assertPathWithinDir,
  fetchImeAssets,
  validateImeManifest,
  verifyImeLicenses,
  verifyImeManifestAndLicenses,
} from "./fetch-ime-assets.mjs";

const REPO_ROOT = process.cwd();

function sha256Of(text) {
  return crypto.createHash("sha256").update(text).digest("hex");
}

function makeSampleManifest(fileOverrides = {}) {
  const x64Content = fileOverrides.x64Content ?? "x64-dll-sample";
  const x86Content = fileOverrides.x86Content ?? "x86-dll-sample";
  const englishContent = fileOverrides.englishContent ?? "english-db-sample";
  const dictContent = fileOverrides.dictContent ?? "pinyin-db-sample";
  return {
    schemaVersion: 1,
    platform: "windows",
    components: {
      tsfShell: {
        id: "sayit-weasel-tsf",
        status: "ready",
        license: "GPL-3.0",
        upstreamRepo: "https://github.com/rime/weasel",
        upstreamCommit: "78ca35b4d2bacd8066ac4379b8ba5b2182b5ada7",
        sourceRepo: "https://github.com/henjicc/sayit-weasel",
        sourceCommit: "b2d8cd9c134af6fd03231bcf11eaa942d651e5bb",
        version: "0.1.1",
        files: [
          {
            arch: "x64",
            filename: "sayit-tsf-x64.dll",
            url: "https://example.com/sayit-tsf-x64.dll",
            sha256: sha256Of(x64Content),
            size: Buffer.byteLength(x64Content),
          },
          {
            arch: "x86",
            filename: "sayit-tsf-x86.dll",
            url: "https://example.com/sayit-tsf-x86.dll",
            sha256: sha256Of(x86Content),
            size: Buffer.byteLength(x86Content),
          },
        ],
      },
      rerank: {
        id: "msime-onnx-rerank",
        status: "ready",
        license: "Apache-2.0",
        sourceRepo: "https://example.com/rerank",
        sourceCommit: "a".repeat(40),
        version: "rerank-v2",
        files: [{
          arch: "any",
          filename: "sample.ort",
          url: "https://example.com/sample.ort",
          sha256: sha256Of("sample"),
          size: 6,
        }],
      },
      dictionary: {
        id: "msime-quanpin",
        status: "ready",
        license: "GPL-3.0",
        sourceRepo: "https://github.com/metasequoiaime/msime-dictionary",
        sourceCommit: "6810e8916d160498620a16fef2135956fecbd485",
        version: "2026.06.30",
        files: [
          {
            arch: "any",
            filename: "msime-english.db",
            url: "https://example.com/english.db",
            sha256: sha256Of(englishContent),
            size: Buffer.byteLength(englishContent),
          },
          {
            arch: "any",
            filename: "msime-pinyin.db",
            url: "https://example.com/pinyin.db",
            sha256: sha256Of(dictContent),
            size: Buffer.byteLength(dictContent),
          },
        ],
      },
    },
  };
}

function setupTempRepo(manifest) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sayit-ime-assets-"));
  fs.mkdirSync(path.join(dir, "ime-packs"), { recursive: true });
  fs.mkdirSync(path.join(dir, "src-tauri", "resources", "licenses"), { recursive: true });
  fs.writeFileSync(path.join(dir, "ime-packs", "windows-ime.json"), JSON.stringify(manifest, null, 2));
  fs.writeFileSync(path.join(dir, "LICENSE"), "GNU GENERAL PUBLIC LICENSE\nVersion 3, 29 June 2007\n");
  fs.writeFileSync(
    path.join(dir, "src-tauri", "resources", "licenses", "GPL-3.0.txt"),
    "GNU GENERAL PUBLIC LICENSE\nVersion 3, 29 June 2007\n",
  );
  fs.writeFileSync(
    path.join(dir, "src-tauri", "resources", "licenses", "MSIME_LICENSES.txt"),
    "Mozilla Public License Version 2.0\n",
  );
  const { tsfShell, dictionary, rerank } = manifest.components;
  fs.writeFileSync(
    path.join(dir, "src-tauri", "resources", "licenses", "WEASEL_AND_IME_NOTICES.txt"),
    [
      tsfShell.upstreamRepo,
      tsfShell.upstreamCommit,
      tsfShell.sourceRepo,
      tsfShell.sourceCommit,
      dictionary.sourceRepo || dictionary.upstreamRepo,
      dictionary.sourceCommit,
      rerank.sourceRepo,
      rerank.sourceCommit,
    ].join("\n"),
  );
  return dir;
}

test("仓库真实 IME 清单与许可文件离线核验通过", () => {
  const { entries } = verifyImeManifestAndLicenses(REPO_ROOT);
  assert.equal(entries.length, 13);
});

test("拒绝非法 SHA256、短 Commit、. / .. / 路径穿越文件名与 version、以及缺失 x86 架构", () => {
  const badSha = makeSampleManifest();
  badSha.components.dictionary.files[0].sha256 = "not-a-sha";
  assert.throws(() => validateImeManifest(badSha), /sha256/);

  const badCommit = makeSampleManifest();
  badCommit.components.tsfShell.sourceCommit = "b2d8cd9";
  assert.throws(() => validateImeManifest(badCommit), /40 位十六进制 Commit/);

  for (const evilName of ["../evil.zip", ".", "..", "sub/file.zip"]) {
    const badFilename = makeSampleManifest();
    badFilename.components.dictionary.files[0].filename = evilName;
    assert.throws(() => validateImeManifest(badFilename), /文件名不合法/);
  }

  for (const evilVersion of ["../escape", ".", "..", "1.0/2.0", "1.0\\2.0"]) {
    const badVersion = makeSampleManifest();
    badVersion.components.dictionary.version = evilVersion;
    assert.throws(() => validateImeManifest(badVersion), /version 必须是安全单段名称/);
  }

  const missingX86 = makeSampleManifest();
  missingX86.components.tsfShell.files = [missingX86.components.tsfShell.files[0]];
  assert.throws(() => validateImeManifest(missingX86), /同时包含 x64 与 x86/);

  const base = path.join(os.tmpdir(), "sayit-cache-root");
  assert.throws(() => assertPathWithinDir(base, path.join(base, "..", "outside.dll")), /越出缓存目录范围/);
});

test("WEASEL_AND_IME_NOTICES.txt 缺失精确 Commit 溯源时报错，且统一支持 sourceRepo 或 upstreamRepo", () => {
  const manifest = makeSampleManifest();
  delete manifest.components.dictionary.sourceRepo;
  manifest.components.dictionary.upstreamRepo = "https://github.com/metasequoiaime/msime-dictionary";
  const dir = setupTempRepo(manifest);
  try {
    verifyImeLicenses(dir, manifest);
    fs.writeFileSync(
      path.join(dir, "src-tauri", "resources", "licenses", "WEASEL_AND_IME_NOTICES.txt"),
      "https://github.com/rime/weasel\n",
    );
    assert.throws(() => verifyImeLicenses(dir, manifest), /缺少 .* 溯源信息/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("拉取资产校验 SHA256、复用本地缓存、拦截超限流与超时并清理临时文件", async () => {
  const payloads = {
    "https://example.com/sample.ort": "sample",
    "https://example.com/sayit-tsf-x64.dll": "x64-dll-sample",
    "https://example.com/sayit-tsf-x86.dll": "x86-dll-sample",
    "https://example.com/english.db": "english-db-sample",
    "https://example.com/pinyin.db": "pinyin-db-sample",
  };
  const manifest = makeSampleManifest();
  const dir = setupTempRepo(manifest);
  try {
    let fetchCalls = 0;
    const mockFetch = async (url) => {
      fetchCalls += 1;
      const content = payloads[url];
      return new Response(content, { status: 200 });
    };

    const first = await fetchImeAssets({ repoRoot: dir, fetchImpl: mockFetch });
    assert.equal(first.downloaded.length, 5);
    assert.equal(first.reused.length, 0);
    assert.equal(fetchCalls, 5);
    assert.ok(first.downloaded.every((file) => file.includes(path.join(".local", "ime-assets"))));

    // 二次拉取命中 SHA256 校验，不再发起网络请求
    const second = await fetchImeAssets({ repoRoot: dir, fetchImpl: mockFetch });
    assert.equal(second.downloaded.length, 0);
    assert.equal(second.reused.length, 5);
    assert.equal(fetchCalls, 5);

    // 超限流式下载立即截断中止，且不遗留 .part 文件
    fs.rmSync(path.join(dir, ".local"), { recursive: true, force: true });
    let aborted = false;
    await assert.rejects(
      () =>
        fetchImeAssets({
          repoRoot: dir,
          fetchImpl: async (_url, { signal }) => {
            signal?.addEventListener("abort", () => {
              aborted = true;
            });
            return {
              ok: true,
              status: 200,
              body: Readable.from([Buffer.alloc(1024, 0x41)]),
            };
          },
        }),
      /超过声明上限/,
    );
    assert.equal(aborted, true);
    const x64Dir = path.join(dir, ".local", "ime-assets", "tsfShell", "0.1.1");
    assert.deepEqual(fs.readdirSync(x64Dir), []);

    // 请求超时必须中止并清理 .part
    await assert.rejects(
      () =>
        fetchImeAssets({
          repoRoot: dir,
          timeoutMs: 30,
          fetchImpl: async (_url, { signal }) =>
            new Promise((_resolve, reject) => {
              signal?.addEventListener("abort", () => reject(signal.reason));
            }),
        }),
      /超时/,
    );
    assert.deepEqual(fs.readdirSync(x64Dir), []);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
