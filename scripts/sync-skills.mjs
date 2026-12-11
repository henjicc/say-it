#!/usr/bin/env node
/**
 * 仓库内项目级 Skill 单一事实源同步与官网可下载 ZIP 打包脚本。
 *
 * 唯一真源：.codex/skills/adapt-sayit-provider/
 * 自动镜像：
 *   - .agents/skills/adapt-sayit-provider/（Antigravity 项目级 Skill 目录）
 *   - .claude/skills/adapt-sayit-provider/（Claude Code 项目级 Skill 目录）
 * 同时产出：
 *   - site/public/skills/adapt-sayit-provider-skill.zip（确定性 ZIP，解压即得 adapt-sayit-provider/）
 *   - site/src/generated/pluginSkillMeta.ts（官网弹窗读取的版本与体积元数据）
 *
 * 用法：
 *   node scripts/sync-skills.mjs          # 同步目录并重新生成 ZIP 与元数据
 *   node scripts/sync-skills.mjs --check  # 仅校验三处目录与产出是否完全一致
 */

import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { deflateRawSync } from "node:zlib";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SKILL_ID = "adapt-sayit-provider";
const SOURCE_DIR = path.join(REPO_ROOT, ".codex", "skills", SKILL_ID);
const MIRROR_DIRS = [
  path.join(REPO_ROOT, ".agents", "skills", SKILL_ID),
  path.join(REPO_ROOT, ".claude", "skills", SKILL_ID),
];
const SITE_ZIP_PATH = path.join(REPO_ROOT, "site", "public", "skills", `${SKILL_ID}-skill.zip`);
const SITE_META_PATH = path.join(REPO_ROOT, "site", "src", "generated", "pluginSkillMeta.ts");

const IGNORE_NAMES = new Set(["__pycache__", ".DS_Store", "Thumbs.db"]);

function listFilesSorted(rootDir, baseDir = rootDir) {
  if (!existsSync(rootDir)) return [];
  const entries = readdirSync(rootDir, { withFileTypes: true }).sort((a, b) =>
    a.name.localeCompare(b.name, "en"),
  );
  const files = [];
  for (const entry of entries) {
    if (IGNORE_NAMES.has(entry.name) || entry.name.endsWith(".pyc")) continue;
    const fullPath = path.join(rootDir, entry.name);
    if (entry.isDirectory()) {
      files.push(...listFilesSorted(fullPath, baseDir));
    } else if (entry.isFile()) {
      const relPath = path.relative(baseDir, fullPath).replace(/\\/g, "/");
      files.push({ relPath, fullPath });
    }
  }
  return files;
}

function parseSkillVersion(skillMdPath) {
  const text = readFileSync(skillMdPath, "utf8");
  const fmMatch = /^---\r?\n([\s\S]*?)\r?\n---/.exec(text);
  if (!fmMatch) {
    throw new Error(`SKILL.md 缺少 YAML frontmatter：${skillMdPath}`);
  }
  const versionMatch = /^\s*version:\s*["']?([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)["']?\s*$/m.exec(
    fmMatch[1],
  );
  if (!versionMatch) {
    throw new Error(`SKILL.md frontmatter 缺少合法 version 字段：${skillMdPath}`);
  }
  return versionMatch[1];
}

// 标准 CRC32（用于纯 Node 确定性 ZIP 生成，零第三方依赖）
const CRC_TABLE = new Uint32Array(256);
for (let i = 0; i < 256; i += 1) {
  let c = i;
  for (let k = 0; k < 8; k += 1) {
    c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  CRC_TABLE[i] = c >>> 0;
}

function crc32(buffer) {
  let crc = 0xffffffff;
  for (let i = 0; i < buffer.length; i += 1) {
    crc = CRC_TABLE[(crc ^ buffer[i]) & 0xff] ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function buildDeterministicZip(entries) {
  // 固定 DOS 时间戳（2026-01-01 00:00:00），保证内容不变时 ZIP 字节完全稳定
  const dosTime = 0x0000;
  const dosDate = ((2026 - 1980) << 9) | (1 << 5) | 1;

  const localParts = [];
  const centralParts = [];
  let offset = 0;

  for (const { name, data } of entries) {
    const nameBytes = Buffer.from(name, "utf8");
    const uncompressed = Buffer.isBuffer(data) ? data : Buffer.from(data);
    const compressed = deflateRawSync(uncompressed, { level: 9 });
    const useDeflate = compressed.length < uncompressed.length;
    const body = useDeflate ? compressed : uncompressed;
    const method = useDeflate ? 8 : 0;
    const crc = crc32(uncompressed);

    const localHeader = Buffer.alloc(30);
    localHeader.writeUInt32LE(0x04034b50, 0);
    localHeader.writeUInt16LE(20, 4);
    localHeader.writeUInt16LE(0x0800, 6); // UTF-8 filename flag
    localHeader.writeUInt16LE(method, 8);
    localHeader.writeUInt16LE(dosTime, 10);
    localHeader.writeUInt16LE(dosDate, 12);
    localHeader.writeUInt32LE(crc, 14);
    localHeader.writeUInt32LE(body.length, 18);
    localHeader.writeUInt32LE(uncompressed.length, 22);
    localHeader.writeUInt16LE(nameBytes.length, 26);
    localHeader.writeUInt16LE(0, 28);

    localParts.push(localHeader, nameBytes, body);

    const centralHeader = Buffer.alloc(46);
    centralHeader.writeUInt32LE(0x02014b50, 0);
    centralHeader.writeUInt16LE(0x0314, 4); // Unix + ZIP 2.0
    centralHeader.writeUInt16LE(20, 6);
    centralHeader.writeUInt16LE(0x0800, 8);
    centralHeader.writeUInt16LE(method, 10);
    centralHeader.writeUInt16LE(dosTime, 12);
    centralHeader.writeUInt16LE(dosDate, 14);
    centralHeader.writeUInt32LE(crc, 16);
    centralHeader.writeUInt32LE(body.length, 20);
    centralHeader.writeUInt32LE(uncompressed.length, 24);
    centralHeader.writeUInt16LE(nameBytes.length, 28);
    centralHeader.writeUInt16LE(0, 30);
    centralHeader.writeUInt16LE(0, 32);
    centralHeader.writeUInt16LE(0, 34);
    centralHeader.writeUInt16LE(0, 36);
    centralHeader.writeUInt32LE((0o100644 << 16) >>> 0, 38);
    centralHeader.writeUInt32LE(offset, 42);

    centralParts.push(centralHeader, nameBytes);
    offset += localHeader.length + nameBytes.length + body.length;
  }

  const centralDir = Buffer.concat(centralParts);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralDir.length, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);

  return Buffer.concat([...localParts, centralDir, eocd]);
}

function buildMetaSource(version, zipBytes) {
  const sizeKb = Math.max(1, Math.round(zipBytes / 1024));
  return `// 由 scripts/sync-skills.mjs 自动生成，请勿手工修改
export const PLUGIN_SKILL_META = {
  id: "${SKILL_ID}",
  version: "${version}",
  zipPath: "./skills/${SKILL_ID}-skill.zip",
  downloadFilename: "${SKILL_ID}-v${version}.zip",
  sizeKb: ${sizeKb},
} as const;
`;
}

function syncDirectory(sourceFiles, targetDir, checkOnly) {
  const issues = [];
  const expectedMap = new Map(sourceFiles.map((f) => [f.relPath, readFileSync(f.fullPath)]));

  if (checkOnly) {
    const actualFiles = listFilesSorted(targetDir);
    const actualRelSet = new Set(actualFiles.map((f) => f.relPath));
    for (const [relPath, expectedBuf] of expectedMap) {
      if (!actualRelSet.has(relPath)) {
        issues.push(`缺失镜像文件：${path.relative(REPO_ROOT, path.join(targetDir, relPath))}`);
        continue;
      }
      const actualBuf = readFileSync(path.join(targetDir, relPath));
      if (!actualBuf.equals(expectedBuf)) {
        issues.push(`镜像内容不一致：${path.relative(REPO_ROOT, path.join(targetDir, relPath))}`);
      }
    }
    for (const file of actualFiles) {
      if (!expectedMap.has(file.relPath)) {
        issues.push(`存在多余镜像文件：${path.relative(REPO_ROOT, file.fullPath)}`);
      }
    }
    return issues;
  }

  rmSync(targetDir, { recursive: true, force: true });
  for (const [relPath, buf] of expectedMap) {
    const dest = path.join(targetDir, relPath);
    mkdirSync(path.dirname(dest), { recursive: true });
    writeFileSync(dest, buf);
  }
  return issues;
}

function main() {
  const checkOnly = process.argv.includes("--check");
  if (!existsSync(SOURCE_DIR)) {
    throw new Error(`找不到 Skill 真源目录：${SOURCE_DIR}`);
  }

  const version = parseSkillVersion(path.join(SOURCE_DIR, "SKILL.md"));
  const sourceFiles = listFilesSorted(SOURCE_DIR);
  const issues = [];

  for (const mirrorDir of MIRROR_DIRS) {
    issues.push(...syncDirectory(sourceFiles, mirrorDir, checkOnly));
  }

  const zipBuffer = buildDeterministicZip(
    sourceFiles.map((file) => ({
      name: `${SKILL_ID}/${file.relPath}`,
      data: readFileSync(file.fullPath),
    })),
  );
  const metaSource = buildMetaSource(version, zipBuffer.length);

  if (checkOnly) {
    if (!existsSync(SITE_ZIP_PATH) || !readFileSync(SITE_ZIP_PATH).equals(zipBuffer)) {
      issues.push(`Skill 打包文件未同步：${path.relative(REPO_ROOT, SITE_ZIP_PATH)}`);
    }
    if (!existsSync(SITE_META_PATH) || readFileSync(SITE_META_PATH, "utf8") !== metaSource) {
      issues.push(`Skill 元数据文件未同步：${path.relative(REPO_ROOT, SITE_META_PATH)}`);
    }
    if (issues.length > 0) {
      console.error("Skill 同步校验失败：\n" + issues.map((item) => `  - ${item}`).join("\n"));
      console.error("请运行：npm run skills:sync");
      process.exit(1);
    }
    console.log(
      `SKILLS SYNC OK: ${SKILL_ID} v${version} (${sourceFiles.length} files, ${Math.round(zipBuffer.length / 1024)} KB)`,
    );
    return;
  }

  mkdirSync(path.dirname(SITE_ZIP_PATH), { recursive: true });
  writeFileSync(SITE_ZIP_PATH, zipBuffer);
  mkdirSync(path.dirname(SITE_META_PATH), { recursive: true });
  writeFileSync(SITE_META_PATH, metaSource, "utf8");

  console.log(
    `Synced ${SKILL_ID} v${version} (${sourceFiles.length} files) -> .agents, .claude, and ${path.relative(REPO_ROOT, SITE_ZIP_PATH)} (${Math.round(zipBuffer.length / 1024)} KB)`,
  );
}

main();
