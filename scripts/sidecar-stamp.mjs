import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";

/** 递归收集路径下的全部文件（跳过构建产物目录），按 POSIX 相对路径稳定排序。 */
function collectFiles(entries, rootDir) {
  const files = [];
  const walk = (target) => {
    if (!existsSync(target)) return;
    const stat = statSync(target);
    if (stat.isFile()) {
      files.push(target);
      return;
    }
    if (!stat.isDirectory()) return;
    for (const item of readdirSync(target, { withFileTypes: true })) {
      if (item.name === "target" || item.name === "node_modules" || item.name === ".git") {
        continue;
      }
      walk(path.join(target, item.name));
    }
  };
  for (const entry of entries) {
    walk(path.resolve(rootDir, entry));
  }
  return files.sort((a, b) => a.localeCompare(b));
}

export function computeInputsFingerprint(entries, rootDir) {
  const files = collectFiles(entries, rootDir);
  const hash = createHash("sha256");
  let latestMtimeMs = 0;
  for (const file of files) {
    const stat = statSync(file);
    if (stat.mtimeMs > latestMtimeMs) latestMtimeMs = stat.mtimeMs;
    const rel = path.relative(rootDir, file).split(path.sep).join("/");
    hash.update(rel);
    hash.update("\0");
    hash.update(readFileSync(file));
    hash.update("\0");
  }
  return {
    fingerprint: hash.digest("hex"),
    latestMtimeMs,
    fileCount: files.length,
  };
}

/**
 * 判断本地开发启动时是否可复用已有 sidecar 二进制。
 * - CI 或显式传 `--force` / `SAYIT_FORCE_SIDECAR_BUILD=1` 时不跳过；
 * - 目标二进制存在且输入指纹与上次一致时跳过；
 * - 首次启用指纹文件且已有二进制晚于全部源码修改时间时，补写指纹并跳过，避免无意义重编。
 */
export function canReuseSidecar({
  name,
  outputPath,
  stampPath,
  inputs,
  variant = null,
  rootDir = process.cwd(),
  argv = process.argv.slice(2),
  env = process.env,
}) {
  const { fingerprint, latestMtimeMs } = computeInputsFingerprint(inputs, rootDir);
  const forced =
    Boolean(env.CI) ||
    env.SAYIT_FORCE_SIDECAR_BUILD === "1" ||
    argv.includes("--force") ||
    argv.includes("--clean");
  if (forced || !existsSync(outputPath)) {
    return { skip: false, fingerprint, variant };
  }

  let stored = null;
  if (existsSync(stampPath)) {
    try {
      stored = JSON.parse(readFileSync(stampPath, "utf8"));
    } catch {
      stored = null;
    }
  }
  if (stored?.fingerprint === fingerprint && (stored.variant ?? null) === variant) {
    return { skip: true, fingerprint, variant, reason: "stamp" };
  }

  // 尚无历史指纹（首次迁移）且已有产物比所有源码更新，直接认可并补落指纹。
  // 带变体（如 CPU/Vulkan）的产物不能用 mtime 猜，必须按变体重建。
  if (!stored && variant === null && statSync(outputPath).mtimeMs >= latestMtimeMs) {
    writeSidecarStamp(stampPath, { name, fingerprint });
    return { skip: true, fingerprint, reason: "mtime-bootstrap" };
  }

  return { skip: false, fingerprint, variant };
}

export function writeSidecarStamp(stampPath, data) {
  mkdirSync(path.dirname(stampPath), { recursive: true });
  writeFileSync(
    stampPath,
    JSON.stringify({ ...data, updatedAt: new Date().toISOString() }, null, 2),
    "utf8",
  );
}
