import assert from "node:assert/strict";
import test from "node:test";

import { checkBashCommand } from "./claude-guard-local-paths.mjs";

test("拦截直接删除 .local-data 的各类命令", () => {
  assert.ok(checkBashCommand("rm -rf .local-data"));
  assert.ok(checkBashCommand("rm -rf ./.local-data/release-keys"));
  assert.ok(checkBashCommand("Remove-Item -Recurse -Force .local-data\\smart-text-ft"));
  assert.ok(checkBashCommand("node -e \"fs.rmSync('.local-data', { recursive: true })\""));
  assert.ok(checkBashCommand("python -c \"import shutil; shutil.rmtree('.local-data/audio-e2e')\""));
});

test("拦截直接删除 .worktrees 与 git clean -fdx", () => {
  assert.ok(checkBashCommand("rm -rf .worktrees"));
  assert.ok(checkBashCommand("rm -rf .worktrees/feat-demo"));
  assert.ok(checkBashCommand("Remove-Item -LiteralPath '.worktrees\\feat-demo' -Recurse -Force"));
  assert.ok(checkBashCommand("cmd /c rmdir /s /q .worktrees\\feat-demo"));
  assert.ok(checkBashCommand("git clean -fdx"));
  assert.ok(checkBashCommand("git clean -X -f"));
});

test("放行安全查询、git worktree remove、清理 .local 与断开子联接点", () => {
  assert.equal(checkBashCommand("git worktree remove .worktrees/feat-demo"), null);
  assert.equal(checkBashCommand("git worktree prune"), null);
  assert.equal(checkBashCommand("npm run clean:local -- --dry-run"), null);
  assert.equal(checkBashCommand("rm -rf .local/tmp"), null);
  assert.equal(checkBashCommand("ls -la .local-data"), null);
  assert.equal(checkBashCommand("cmd /c rmdir .worktrees\\feat-demo\\node_modules"), null);
});
