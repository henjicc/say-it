import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, rmdirSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import { cleanLocal, parseCleanArgs, resolveCleanTargets } from "./clean-local.mjs";

function makeTempRepo() {
  return mkdtempSync(path.join(os.tmpdir(), "sayit-clean-local-"));
}

test("parseCleanArgs 支持 --dry-run 与多个 --only 参数", () => {
  assert.deepEqual(parseCleanArgs(["--dry-run", "--only=tmp,bench", "--only", "scratch"]), {
    help: false,
    dryRun: true,
    only: ["tmp", "bench", "scratch"],
  });
});

test("resolveCleanTargets 拒绝越界访问 .local-data 与 .worktrees", () => {
  const repo = makeTempRepo();
  try {
    assert.throws(() => resolveCleanTargets(repo, ["../.local-data"]), /越界/);
    assert.throws(() => resolveCleanTargets(repo, ["../.worktrees/feat-x"]), /越界/);
    assert.throws(() => resolveCleanTargets(repo, ["."]), /越界/);
    assert.throws(() => resolveCleanTargets(repo, [path.join(repo, ".local-data")]), /相对子路径/);
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
});

test("cleanLocal 支持 --dry-run、--only 且绝不触碰 .local-data 和 .worktrees", () => {
  const repo = makeTempRepo();
  try {
    mkdirSync(path.join(repo, ".local", "tmp"), { recursive: true });
    mkdirSync(path.join(repo, ".local", "bench"), { recursive: true });
    mkdirSync(path.join(repo, ".local-data", "release-keys"), { recursive: true });
    mkdirSync(path.join(repo, ".worktrees", "feat-demo"), { recursive: true });
    writeFileSync(path.join(repo, ".local", "tmp", "a.log"), "hello");
    writeFileSync(path.join(repo, ".local", "bench", "b.json"), "{}");
    writeFileSync(path.join(repo, ".local-data", "release-keys", "key.pem"), "secret");
    writeFileSync(path.join(repo, ".worktrees", "feat-demo", "note.txt"), "wip");

    const preview = cleanLocal({ repoRoot: repo, dryRun: true });
    assert.equal(preview.items.length, 2);
    assert.equal(existsSync(path.join(repo, ".local", "tmp", "a.log")), true);

    const onlyTmp = cleanLocal({ repoRoot: repo, only: ["tmp"] });
    assert.equal(onlyTmp.items.length, 1);
    assert.equal(existsSync(path.join(repo, ".local", "tmp")), false);
    assert.equal(existsSync(path.join(repo, ".local", "bench", "b.json")), true);

    const rest = cleanLocal({ repoRoot: repo });
    assert.equal(rest.items.length, 1);
    assert.equal(existsSync(path.join(repo, ".local", "bench")), false);
    assert.equal(existsSync(path.join(repo, ".local-data", "release-keys", "key.pem")), true);
    assert.equal(existsSync(path.join(repo, ".worktrees", "feat-demo", "note.txt")), true);
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
});

test("cleanLocal 检测到目录联接点/符号链接时立即中止且不删除原目录", () => {
  const repo = makeTempRepo();
  try {
    const protectedDir = path.join(repo, ".local-data", "important");
    mkdirSync(protectedDir, { recursive: true });
    writeFileSync(path.join(protectedDir, "keep.txt"), "keep");

    const localTmp = path.join(repo, ".local", "tmp");
    mkdirSync(localTmp, { recursive: true });
    const linkPath = path.join(localTmp, "linked-dir");
    symlinkSync(protectedDir, linkPath, process.platform === "win32" ? "junction" : "dir");

    assert.throws(() => cleanLocal({ repoRoot: repo }), /符号链接或联接点/);
    assert.equal(existsSync(path.join(protectedDir, "keep.txt")), true);
    assert.equal(existsSync(linkPath), true);

    // 先断开联接点/符号链接后再清理临时目录，避免测试清理误触源目录。
    if (process.platform === "win32") {
      rmdirSync(linkPath);
    } else {
      unlinkSync(linkPath);
    }
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
});
