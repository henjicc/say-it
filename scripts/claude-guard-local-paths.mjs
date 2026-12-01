// Claude Code PreToolUse（Bash）防误删钩子：
// 拦截直接删除 `.worktrees/` 或 `.local-data/` 的命令，以及会清空忽略目录的 `git clean -x/-X`。
// Worktree 必须走「核验无联接点 → git worktree remove → git worktree prune」；
// `.local-data/` 为本机持久数据，不得由 Agent 命令行直接删除。
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const DELETE_VERBS =
  /(?:^|[;&|()\n`])\s*(?:cmd(?:\.exe)?\s+\/c\s+)?(?:(?:sudo|pwsh|powershell(?:\.exe)?)\s+[^\n;|&]*?\s+)?(?:rm|rmdir|rd|del|erase|unlink|shred|remove-item|ri)\b/i;

const SCRIPT_DELETE =
  /\b(?:rmSync|rmdirSync|unlinkSync|shutil\.rmtree|Directory\]::Delete)\b/i;

const GIT_CLEAN_IGNORED =
  /(?:^|[;&|()\n`])\s*git\s+clean\b[^\n;|&]*?(?:\s-[a-zA-Z]*[xX][a-zA-Z]*\b)/;

// 提取命令中提及 `.local-data` 或 `.worktrees` 的路径片段。
const LOCAL_DATA_TOKEN = /(?:^|[\s"'`(=,;:/\\])\.local-data(?:[/\\][^\s"'`&|;)]*)?/i;
const WORKTREE_ROOT_TOKEN = /(?:^|[\s"'`(=,;:/\\])\.worktrees(?:[/\\](?:[^/\\\s"'`&|;)]+[/\\]?)?)?(?=$|[\s"'`&|;)])/i;

// 在 worktree 子目录里用不带 /s 的 `rmdir` 断开单层联接点（例如 `.worktrees/feat-a/node_modules`）属于安全卸载步骤。
function isSafeJunctionUnlink(command) {
  const isBareRmdir = /(?:^|[;&|()\n`])\s*(?:cmd(?:\.exe)?\s+\/c\s+)?(?:rmdir|rd)\s+(?!.*(?:\/s\b|-r\b|-rf\b|-recurse\b))/i.test(command);
  if (!isBareRmdir) return false;
  if (LOCAL_DATA_TOKEN.test(command)) return false;
  // 必须至少深入到 `.worktrees/<slug>/<subpath>`，禁止 rmdir `.worktrees` 或 `.worktrees/<slug>`。
  return !WORKTREE_ROOT_TOKEN.test(command);
}

/** 返回拦截原因；允许执行时返回 null。 */
export function checkBashCommand(command) {
  if (typeof command !== "string" || !command.trim()) return null;

  if (GIT_CLEAN_IGNORED.test(command)) {
    return "已拦截 `git clean -x/-X`：该命令会连带清空已忽略的 `.local-data/` 与 `.worktrees/`。清理一次性产物请改用 `npm run clean:local`。";
  }

  const isDestructive = DELETE_VERBS.test(command) || SCRIPT_DELETE.test(command);
  if (!isDestructive) return null;

  if (LOCAL_DATA_TOKEN.test(command)) {
    return "已拦截删除 `.local-data/` 的命令：`.local-data/` 存放不可重建的本机持久数据（私钥、微调模型、评测集、回归基线），禁止由命令直接删除。";
  }

  if (/(?:^|[\s"'`(=,;:/\\])\.worktrees(?:$|[/\\\s"'`&|;)])/i.test(command)) {
    if (isSafeJunctionUnlink(command)) return null;
    if (WORKTREE_ROOT_TOKEN.test(command) || SCRIPT_DELETE.test(command) || /(?:\s-[a-zA-Z]*[rR]|-Recurse|\/s\b)/i.test(command)) {
      return "已拦截直接删除 `.worktrees/` 的命令：删除 worktree 必须先核验联接点归零，再使用 `git worktree remove` 与 `git worktree prune`。";
    }
  }

  return null;
}

function main() {
  const raw = readFileSync(0, "utf8").trim();
  if (!raw) return;
  let payload;
  try {
    payload = JSON.parse(raw);
  } catch {
    return;
  }
  const command = payload?.tool_input?.command;
  const reason = checkBashCommand(command);
  if (reason) {
    process.stderr.write(`${reason}\n`);
    process.exit(2);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main();
}
