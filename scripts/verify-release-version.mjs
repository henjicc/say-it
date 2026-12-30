import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

import { verifyImeManifestAndLicenses } from "./fetch-ime-assets.mjs";
import { extractReleaseNotes } from "./release-notes.mjs";

/**
 * 把 `v1.2.3` 这样的 tag 还原成版本号。
 *
 * 只接受 `v` + 三段数字（可带预发布/构建后缀），与工作流的 `tags: 'v*.*.*'` 保持一致。
 */
export function versionFromTag(tag) {
  const match = /^v(\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?)$/.exec(String(tag ?? "").trim());
  if (!match) throw new Error(`发布 tag 必须形如 v1.2.3，收到的是：${tag}`);
  return match[1];
}

/**
 * 校验推送的 tag 与仓库里记录的版本号一致，并确保 CHANGELOG.md 已写该版本更新日志。
 *
 * 发布流水线全程只读 `package.json` 的版本来命名资产、拟标题、取 CHANGELOG 小节，
 * 从不看 tag 本身。版本号漏改或漏写更新日志时必须在最早阶段失败，避免跑完双平台构建才报错。
 */
export function verifyReleaseVersion(tag, versions, changelog) {
  const expected = versionFromTag(tag);
  const mismatches = Object.entries(versions)
    .filter(([, value]) => value !== expected)
    .map(([source, value]) => `${source} 是 ${value}`);
  if (mismatches.length > 0) {
    throw new Error(`发布 tag ${tag} 对应版本 ${expected}，但 ${mismatches.join("，")}。`);
  }
  if (typeof changelog === "string") {
    extractReleaseNotes(changelog, expected);
  }
  return expected;
}

/** `Cargo.toml` 里 `[package]` 小节的 `version`。 */
export function cargoPackageVersion(toml) {
  const section = toml.split(/^\[/m).find((part) => part.startsWith("package]"));
  return section && /^version\s*=\s*"([^"]+)"/m.exec(section)?.[1];
}

/** `Cargo.lock` 里指定 `[[package]]` 的 `version`（同名时优先无 `source` 的工作区本地包）。 */
export function cargoLockPackageVersion(lockText, packageName) {
  if (typeof lockText !== "string" || !packageName) return undefined;
  const blocks = lockText.split(/^\[\[package\]\]\s*$/m).slice(1);
  let fallback;
  for (const block of blocks) {
    const body = block.split(/^\[(?!\[)/m)[0];
    const nameMatch = /^name\s*=\s*"([^"]+)"/m.exec(body);
    if (nameMatch?.[1] !== packageName) continue;
    const versionMatch = /^version\s*=\s*"([^"]+)"/m.exec(body);
    if (!versionMatch?.[1]) continue;
    if (!/^source\s*=/m.test(body)) {
      return versionMatch[1];
    }
    fallback ??= versionMatch[1];
  }
  return fallback;
}

/** 读取仓库内所有受发布版本校验约束的版本号映射。 */
export function readRepoReleaseVersions(root = process.cwd()) {
  const readJson = (file) => JSON.parse(fs.readFileSync(path.join(root, file), "utf8"));
  const pkg = readJson("package.json");
  const lock = readJson("package-lock.json");
  const tauriConf = readJson("src-tauri/tauri.conf.json");
  const cargoToml = fs.readFileSync(path.join(root, "src-tauri/Cargo.toml"), "utf8");
  const cargoLock = fs.readFileSync(path.join(root, "src-tauri/Cargo.lock"), "utf8");
  const nativeCargoToml = fs.readFileSync(path.join(root, "native/Cargo.toml"), "utf8");
  const nativeCargoLock = fs.readFileSync(path.join(root, "native/Cargo.lock"), "utf8");
  return {
    "package.json": pkg.version,
    "package-lock.json": lock.version,
    'package-lock.json packages[""]': lock.packages?.[""]?.version,
    "src-tauri/tauri.conf.json": tauriConf.version,
    "src-tauri/Cargo.toml": cargoPackageVersion(cargoToml),
    "src-tauri/Cargo.lock (say-it)": cargoLockPackageVersion(cargoLock, "say-it"),
    "native/Cargo.toml": cargoPackageVersion(nativeCargoToml),
    "native/Cargo.lock (sayit-nsh)": cargoLockPackageVersion(nativeCargoLock, "sayit-nsh"),
  };
}

function main() {
  const root = process.cwd();
  const versions = readRepoReleaseVersions(root);
  const changelog = fs.readFileSync(path.join(root, "CHANGELOG.md"), "utf8");
  const tag = process.argv[2] || `v${versions["package.json"]}`;
  const version = verifyReleaseVersion(tag, versions, changelog);
  verifyImeManifestAndLicenses(root);
  process.stdout.write(`版本、更新日志与 IME 清单/许可校验通过：${version}\n`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main();
}
