import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

import { buildAssetUrls } from "./updater-manifest.mjs";

/**
 * 从 CHANGELOG 中取出某个版本那一节的全文。
 *
 * 原来的正则写成 `^## \[版本\].*?(?=^## \[|$)` 并带 `ms` 标志。`m` 让 `$` 匹配**每行**
 * 行尾，惰性的 `.*?` 于是在标题那一行的行尾就被前瞻满足——每次发布的 GitHub Release
 * 说明都只剩 `## [x.y.z] - 日期` 这一行标题，正文全部丢失，而且流程本身不会报错。
 *
 * 所以：用 `[\s\S]*?` 跨行，用 `(?:^|\n)` 定位小节开头（不再需要 `m`），结束条件用
 * 下一节的 `\n## [` 或字符串真正的结尾。
 */
export function extractReleaseNotes(changelog, version) {
  const escaped = version.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = changelog.match(
    new RegExp(`(?:^|\\n)## \\[${escaped}\\][\\s\\S]*?(?=\\n## \\[|$)`),
  );
  if (!match) {
    throw new Error(`Release notes for version ${version} were not found in CHANGELOG.md.`);
  }
  const section = match[0].trim();
  const body = extractSectionBody(section);
  if (!hasSubstantiveReleaseNotes(body)) {
    throw new Error(`Release notes for version ${version} in CHANGELOG.md must contain non-empty entries.`);
  }
  return section;
}

/** 去掉首行 `## [x.y.z]` 标题，供应用内更新弹窗直接渲染该版本变更内容。 */
export function extractReleaseNotesBody(changelog, version) {
  return extractSectionBody(extractReleaseNotes(changelog, version));
}

function extractSectionBody(section) {
  const newlineIndex = section.indexOf("\n");
  if (newlineIndex < 0) return "";
  return section.slice(newlineIndex + 1).trim();
}

function hasSubstantiveReleaseNotes(body) {
  const withoutComments = body.replace(/<!--[\s\S]*?-->/g, "");
  return withoutComments.split(/\r?\n/).some((line) => {
    const trimmed = line.trim();
    if (!trimmed) return false;
    if (/^#{1,6}\s+/.test(trimmed)) return false;
    if (/^[-*_]{3,}$/.test(trimmed)) return false;
    if (/^[-*+]\s*$/.test(trimmed)) return false;
    if (/^(?:[-*+]\s+)?(?:todo|tbd|待补充|暂无|占位)\.?$/i.test(trimmed)) return false;
    return true;
  });
}

/** 生成放在 Release 描述顶部的快捷下载区块（CNB 国内加速 + GitHub 直链）。 */
export function buildReleaseDownloadsSection(version) {
  const tag = `v${version}`;
  const rows = [
    { label: "Windows（x64 安装包）", filename: `SayIt_${version}_x64-setup.exe` },
    { label: "macOS（Apple Silicon `arm64`）", filename: `SayIt_${version}_arm64.dmg` },
  ].map(({ label, filename }) => {
    const [cnbUrl, githubUrl] = buildAssetUrls({ tag, filename, includeCnb: true });
    return `| ${label} | [${filename}](${cnbUrl}) | [${filename}](${githubUrl}) |`;
  });
  return [
    "## 立即下载",
    "",
    "| 平台 | 国内高速下载（CNB） | GitHub 下载 |",
    "| --- | --- | --- |",
    ...rows,
    "",
    "> 提示：国内镜像保留最近两个正式版，历史旧版若失效请点击右侧 GitHub 下载。",
  ].join("\n");
}

/** 发布说明 = 顶部快捷下载区块 + 该版本的 CHANGELOG 小节 + 模型包说明。 */
export function buildReleaseNotes(changelog, version, modelNotes) {
  return `${buildReleaseDownloadsSection(version)}\n\n---\n\n${extractReleaseNotes(changelog, version)}\n\n---\n\n${modelNotes.trim()}\n`;
}

function main() {
  const root = process.cwd();
  const version = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8")).version;
  const changelog = fs.readFileSync(path.join(root, "CHANGELOG.md"), "utf8");
  const modelNotes = fs.readFileSync(path.join(root, "model-packs/RELEASE_NOTES.md"), "utf8");
  const output = process.argv[2];
  if (!output) throw new Error("用法：node scripts/release-notes.mjs <输出文件>");
  fs.writeFileSync(output, buildReleaseNotes(changelog, version, modelNotes));
  process.stdout.write(`已写入 ${output}（${version}）\n`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main();
}
