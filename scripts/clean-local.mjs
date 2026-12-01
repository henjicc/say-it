// 安全清理仓库内一次性本机产物目录 `.local/`。
// 只允许操作 `<repoRoot>/.local/` 内部，严禁触碰 `.local-data/` 与 `.worktrees/`；
// 删除前递归检测符号链接与 Windows 联接点，发现即中止，防止连带删除源目录。
import { existsSync, lstatSync, readdirSync, rmSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const DEFAULT_REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

export function parseCleanArgs(argv) {
  let dryRun = false;
  const only = [];
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--dry-run" || arg === "-n") {
      dryRun = true;
    } else if (arg === "--only") {
      const value = argv[++i];
      if (!value) throw new Error("--only 缺少目录参数");
      only.push(...value.split(",").filter(Boolean));
    } else if (arg.startsWith("--only=")) {
      const value = arg.slice("--only=".length);
      if (!value) throw new Error("--only 缺少目录参数");
      only.push(...value.split(",").filter(Boolean));
    } else if (arg === "--help" || arg === "-h") {
      return { help: true, dryRun, only };
    } else {
      throw new Error(`不支持的参数：${arg}`);
    }
  }
  return { help: false, dryRun, only };
}

function isInside(parent, child) {
  const rel = path.relative(parent, child);
  return rel !== "" && !rel.startsWith("..") && !path.isAbsolute(rel);
}

/**
 * 解析并校验允许清理的目标路径：全部必须严格位于 `<repoRoot>/.local/` 之下。
 * 未指定 `only` 时返回 `.local/` 下的全部直接子项。
 */
export function resolveCleanTargets(repoRoot, only = []) {
  const localRoot = path.resolve(repoRoot, ".local");
  if (only.length === 0) {
    if (!existsSync(localRoot)) return { localRoot, targets: [] };
    if (lstatSync(localRoot).isSymbolicLink()) {
      throw new Error(`拒绝清理：${localRoot} 本身是符号链接或联接点`);
    }
    const entries = readdirSync(localRoot).map((name) => path.join(localRoot, name));
    return { localRoot, targets: entries };
  }

  const targets = [];
  for (const raw of only) {
    const trimmed = raw.trim();
    if (!trimmed || path.isAbsolute(trimmed) || /^[a-zA-Z]:/.test(trimmed)) {
      throw new Error(`--only 仅接受 .local/ 下的相对子路径，收到：${raw}`);
    }
    const resolved = path.resolve(localRoot, trimmed);
    if (!isInside(localRoot, resolved)) {
      throw new Error(`拒绝越界清理路径（必须位于 .local/ 内）：${raw}`);
    }
    targets.push(resolved);
  }
  return { localRoot, targets: [...new Set(targets)] };
}

/** 递归扫描符号链接与 Windows 目录联接点（不跟随链接）。 */
export function findReparsePoints(rootPath) {
  if (!existsSync(rootPath)) return [];
  const found = [];
  const pending = [rootPath];
  while (pending.length > 0) {
    const current = pending.pop();
    const stat = lstatSync(current);
    if (stat.isSymbolicLink()) {
      found.push(current);
      continue;
    }
    if (!stat.isDirectory()) continue;
    for (const entry of readdirSync(current)) {
      pending.push(path.join(current, entry));
    }
  }
  return found;
}

function measureEntry(targetPath) {
  const stat = lstatSync(targetPath);
  if (!stat.isDirectory()) return { files: 1, bytes: stat.size };
  let files = 0;
  let bytes = 0;
  const pending = [targetPath];
  while (pending.length > 0) {
    const current = pending.pop();
    for (const entry of readdirSync(current)) {
      const child = path.join(current, entry);
      const childStat = lstatSync(child);
      if (childStat.isDirectory()) {
        pending.push(child);
      } else {
        files += 1;
        bytes += childStat.size;
      }
    }
  }
  return { files, bytes };
}

function formatBytes(bytes) {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(2)} GiB`;
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(2)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}

export function cleanLocal({ repoRoot = DEFAULT_REPO_ROOT, dryRun = false, only = [] } = {}) {
  const { localRoot, targets } = resolveCleanTargets(repoRoot, only);
  if (existsSync(localRoot) && lstatSync(localRoot).isSymbolicLink()) {
    throw new Error(`拒绝清理：${localRoot} 本身是符号链接或联接点`);
  }

  const existingTargets = targets.filter((t) => existsSync(t));
  const reparsePoints = [];
  for (const target of existingTargets) {
    reparsePoints.push(...findReparsePoints(target));
  }
  if (reparsePoints.length > 0) {
    throw new Error(
      `检测到未断开的符号链接或联接点，已中止清理：\n${reparsePoints.map((p) => `  - ${p}`).join("\n")}`,
    );
  }

  const summary = [];
  for (const target of existingTargets) {
    const stats = measureEntry(target);
    summary.push({
      path: target,
      relative: path.relative(repoRoot, target).replace(/\\/g, "/"),
      ...stats,
    });
    if (!dryRun) {
      rmSync(target, { recursive: true, force: true });
    }
  }
  return { localRoot, dryRun, items: summary };
}

function main() {
  const parsed = parseCleanArgs(process.argv.slice(2));
  if (parsed.help) {
    console.log("用法：node scripts/clean-local.mjs [--dry-run|-n] [--only=<子路径>[,...]]");
    console.log("说明：仅清理仓库内 .local/ 下的一次性临时产物，永不触碰 .local-data/ 与 .worktrees/。");
    return;
  }
  const result = cleanLocal({ dryRun: parsed.dryRun, only: parsed.only });
  if (result.items.length === 0) {
    console.log(parsed.dryRun ? "[clean:local] 预览：.local/ 中没有可清理的条目。" : "[clean:local] .local/ 中没有可清理的条目。");
    return;
  }
  const totalBytes = result.items.reduce((sum, item) => sum + item.bytes, 0);
  const totalFiles = result.items.reduce((sum, item) => sum + item.files, 0);
  const verb = parsed.dryRun ? "将清理" : "已清理";
  console.log(`[clean:local] ${verb} ${result.items.length} 项（${totalFiles} 文件，${formatBytes(totalBytes)}）：`);
  for (const item of result.items) {
    console.log(`  - ${item.relative}（${item.files} 文件，${formatBytes(item.bytes)}）`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    main();
  } catch (error) {
    console.error(`[clean:local] ${error.message}`);
    process.exit(1);
  }
}
