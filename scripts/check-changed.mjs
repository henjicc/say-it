import { existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import path from "node:path";
import { pathToFileURL } from "node:url";

const DOC_ONLY_EXTS = new Set([".md", ".txt"]);
const DOC_ONLY_FILES = new Set(["LICENSE", ".gitignore", ".gitattributes", "CHANGELOG.md"]);
const SCRIPT_TEST_OVERRIDES = {
  "scripts/run-native-tests.mjs": "scripts/package-native.test.mjs",
  "scripts/package-native-windows.mjs": "scripts/package-native.test.mjs",
  "scripts/package-native-macos.mjs": "scripts/package-native.test.mjs",
};

function normalizePath(filePath) {
  return filePath.replace(/\\/g, "/").replace(/^\.\//, "").trim();
}

function isDocOnly(rel) {
  if (rel.startsWith("docs/") || DOC_ONLY_FILES.has(rel)) return true;
  const ext = path.posix.extname(rel).toLowerCase();
  return DOC_ONLY_EXTS.has(ext);
}

function isMacOnlyRust(rel) {
  return (
    rel.startsWith("src-tauri/macos/") ||
    rel === "src-tauri/src/macos_native.rs" ||
    rel.includes("_macos.rs") ||
    rel.endsWith("/macos.rs") ||
    rel.includes("/native_mac/")
  );
}

function isWindowsOnlyRust(rel) {
  return (
    rel === "src-tauri/src/windows_native.rs" ||
    rel.includes("_windows.rs") ||
    rel.endsWith("/windows.rs") ||
    rel.includes("/native_win/")
  );
}

/** 把 `src-tauri/src/.../*.rs` 转为 `cargo test` 可匹配的模块过滤词。 */
export function rustModuleFilterForFile(rel, platform = process.platform) {
  if (!rel.startsWith("src-tauri/src/") || !rel.endsWith(".rs")) return null;
  if (platform === "win32" && isMacOnlyRust(rel)) return null;
  if (platform === "darwin" && isWindowsOnlyRust(rel)) return null;

  const inner = rel.slice("src-tauri/src/".length, -".rs".length);
  if (inner === "main" || inner === "lib" || inner === "prelude") return null;

  const parts = inner.split("/");
  if (parts[parts.length - 1] === "mod") {
    parts.pop();
    if (parts.length === 0) return null;
    // mod.rs 用父模块前缀标记，后续若同目录下已有具体子文件改动则收敛掉，避免误跑整目录快照测试。
    return { filter: `${parts.join("::")}::`, isModFile: true, dir: parts.join("/") };
  }
  const stem = parts[parts.length - 1];
  // 独立测试子文件（如 upload_tests.rs）可能挂在 `tests::upload_tests` 下，直接用文件名做子串过滤最稳。
  if (stem.endsWith("_tests") || stem === "tests") {
    return {
      filter: stem === "tests" && parts.length > 1 ? parts.slice(0, -1).join("::") : stem,
      isModFile: false,
      dir: parts.slice(0, -1).join("/"),
    };
  }
  return {
    filter: parts.join("::"),
    isModFile: false,
    dir: parts.slice(0, -1).join("/"),
  };
}

function isMacOnlyNativeRust(rel) {
  return rel.includes("_macos.rs") || rel.endsWith("/macos.rs");
}

const WINDOWS_ONLY_NATIVE_FILES = new Set([
  "native/src/win_hotkey.rs",
  "native/src/context_probe.rs",
  "native/src/ime_candidate.rs",
  "native/src/ime_panel.rs",
  "native/src/texture.rs",
  "native/src/pointer.rs",
  "native/src/screenshot.rs",
]);

function isWindowsOnlyNativeRust(rel) {
  return (
    rel.startsWith("native/windows/") ||
    WINDOWS_ONLY_NATIVE_FILES.has(rel) ||
    rel.includes("_windows.rs") ||
    rel.endsWith("/windows.rs")
  );
}

/** 把 `native/src/.../*.rs` 转为 `native:test` 可匹配的模块过滤词。 */
export function nativeRustModuleFilterForFile(rel, platform = process.platform) {
  if (!rel.startsWith("native/src/") || !rel.endsWith(".rs")) return null;
  if (platform === "win32" && isMacOnlyNativeRust(rel)) return null;
  if (platform === "darwin" && isWindowsOnlyNativeRust(rel)) return null;

  const inner = rel.slice("native/src/".length, -".rs".length);
  if (inner === "main" || inner === "lib") return null;

  const parts = inner.split("/");
  if (parts[parts.length - 1] === "mod") {
    parts.pop();
    if (parts.length === 0) return null;
    return { filter: `${parts.join("::")}::`, isModFile: true, dir: parts.join("/") };
  }
  return {
    filter: parts.join("::"),
    isModFile: false,
    dir: parts.slice(0, -1).join("/"),
  };
}

function isNativeSharedDependency(rel, platform) {
  if (
    rel === "src-tauri/src/desktop/system_mute.rs" ||
    rel.startsWith("src-tauri/crates/sayit-sdk-host/") ||
    rel.startsWith("src-tauri/crates/overlay-core/")
  ) {
    return true;
  }
  if (rel.startsWith("src-tauri/src/ocr/")) {
    if (platform === "win32" && isMacOnlyRust(rel)) return false;
    if (platform === "darwin" && (isWindowsOnlyRust(rel) || rel === "src-tauri/src/ocr/engine.rs")) {
      return false;
    }
    return true;
  }
  if (
    rel === "src-tauri/src/macos_native.rs" ||
    rel.startsWith("src-tauri/macos/") ||
    rel.startsWith("src-tauri/crates/overlay-macos/")
  ) {
    return platform === "darwin";
  }
  return false;
}

/**
 * 按改动文件列表规划最小必要检查集合。
 * 原则：未改动的子包、引擎、网站、脚本、生产打包一概不跑。
 */
export function planChecks(rawFiles, { platform = process.platform, rootDir = process.cwd() } = {}) {
  const files = Array.from(new Set(rawFiles.map(normalizePath).filter(Boolean)));
  const steps = [];

  const meaningful = files.filter((rel) => !isDocOnly(rel));
  if (meaningful.length === 0) {
    return { files, steps };
  }

  // 1. 前端（ui/）
  const uiFiles = meaningful.filter(
    (rel) =>
      rel.startsWith("ui/src/") ||
      rel === "ui/index.html" ||
      rel === "ui/indicator.html" ||
      rel === "tsconfig.json" ||
      rel === "vite.config.ts",
  );
  if (uiFiles.length > 0) {
    steps.push({
      label: "前端类型检查",
      command: "npm",
      args: ["run", "typecheck"],
    });
    const uiCodeFiles = uiFiles.filter((rel) => rel.startsWith("ui/src/") && /\.(ts|tsx)$/.test(rel));
    const vitestTargets = new Set(uiCodeFiles);
    if (uiCodeFiles.some((rel) => rel.startsWith("ui/src/i18n/"))) {
      vitestTargets.add("ui/src/i18n/i18n.test.tsx");
    }
    if (vitestTargets.size > 0) {
      steps.push({
        label: "受影响的前端单测",
        command: "npx",
        args: ["vitest", "related", ...Array.from(vitestTargets), "--run", "--passWithNoTests"],
      });
    }
  }

  // 2. SDK Runtime（仅改动 sdk-runtime/ 时检查）
  if (meaningful.some((rel) => rel.startsWith("sdk-runtime/") || rel === "tsconfig.sdk-runtime.json")) {
    steps.push({
      label: "SDK Runtime 类型检查",
      command: "npm",
      args: ["run", "sdk-runtime:typecheck"],
    });
  }

  // 3. 官网（仅改动 site/ 时检查）
  if (
    meaningful.some(
      (rel) =>
        rel.startsWith("site/") || rel === "vite.site.config.ts" || rel === "tsconfig.site.json",
    )
  ) {
    steps.push({
      label: "官网类型检查",
      command: "npm",
      args: ["run", "site:typecheck"],
    });
  }

  // 4. Node 脚本（只跑对应改动脚本的同名 .test.mjs）
  const scriptFiles = meaningful.filter((rel) => rel.startsWith("scripts/") && rel.endsWith(".mjs"));
  if (scriptFiles.length > 0) {
    const scriptTests = new Set();
    for (const rel of scriptFiles) {
      if (rel.endsWith(".test.mjs")) {
        if (existsSync(path.resolve(rootDir, rel))) scriptTests.add(rel);
      } else {
        const override = SCRIPT_TEST_OVERRIDES[rel];
        const candidate = override ?? rel.replace(/\.mjs$/, ".test.mjs");
        if (existsSync(path.resolve(rootDir, candidate))) scriptTests.add(candidate);
      }
    }
    if (scriptTests.size > 0) {
      steps.push({
        label: "受影响的脚本单测",
        command: "node",
        args: ["--test", ...Array.from(scriptTests).sort()],
      });
    }
  }

  // 5. Rust 子 crate（只有改到对应目录才检查）
  if (meaningful.some((rel) => rel.startsWith("src-tauri/crates/overlay-core/"))) {
    steps.push({
      label: "overlay-core 单测",
      command: "cargo",
      args: ["test", "--manifest-path", "src-tauri/Cargo.toml", "-p", "sayit-overlay-core"],
    });
  }
  if (meaningful.some((rel) => rel.startsWith("src-tauri/crates/overlay-macos/"))) {
    if (platform === "darwin") {
      steps.push({
        label: "overlay-macos 单测",
        command: "cargo",
        args: ["test", "--manifest-path", "src-tauri/Cargo.toml", "-p", "sayit-overlay-macos"],
      });
    } else {
      steps.push({
        label: "overlay-macos 交叉检查",
        command: "npm",
        args: ["run", "check:mac-overlay"],
      });
    }
  }
  if (meaningful.some((rel) => rel.startsWith("src-tauri/crates/sayit-sdk-host/"))) {
    steps.push({
      label: "sayit-sdk-host 单测",
      command: "npm",
      args: ["run", "test:rust", "--", "-p", "sayit-sdk-host"],
    });
  }
  if (meaningful.some((rel) => rel.startsWith("src-tauri/llm-engine/"))) {
    steps.push({
      label: "llm-engine 构建与单测",
      command: "cargo",
      args: ["test", "--release", "--manifest-path", "src-tauri/Cargo.toml", "-p", "sayit-llm-engine"],
    });
  }
  if (platform === "win32" && meaningful.some((rel) => rel.startsWith("src-tauri/context-probe/"))) {
    steps.push({
      label: "context-probe 构建",
      command: "npm",
      args: ["run", "context-probe:build", "--", "--force"],
    });
    steps.push({
      label: "context-probe 测试",
      command: "npm",
      args: ["run", "context-probe:test"],
    });
  }

  // 6. Rust 主包（按改动文件精确过滤模块测试；无模块过滤词时只做 cargo check）
  const mainRustFiles = meaningful.filter(
    (rel) =>
      rel.startsWith("src-tauri/src/") ||
      rel === "src-tauri/Cargo.toml" ||
      rel === "src-tauri/build.rs" ||
      (platform === "darwin" && rel.startsWith("src-tauri/macos/")),
  );
  if (mainRustFiles.length > 0) {
    const entries = mainRustFiles
      .map((rel) => rustModuleFilterForFile(rel, platform))
      .filter(Boolean);
    const concreteDirs = new Set(entries.filter((e) => !e.isModFile).map((e) => e.dir));
    const filters = Array.from(
      new Set(
        entries
          .filter((e) => !e.isModFile || !concreteDirs.has(e.dir))
          .map((e) => e.filter),
      ),
    ).sort();

    if (filters.length > 0) {
      steps.push({
        label: `受影响的 Rust 主包单测 (${filters.join(", ")})`,
        command: "node",
        args: ["scripts/run-rust-tests.mjs", "--bin", "say-it", "--", ...filters],
      });
    } else {
      steps.push({
        label: "Rust 主包编译检查",
        command: "cargo",
        args: ["check", "--manifest-path", "src-tauri/Cargo.toml", "--bin", "say-it"],
      });
    }
  }

  // 7. 原生桌面端（native/、shared/ 或 native/ 共享挂载与依赖的 src-tauri 模块）：
  //    仅单文件 native/src/*.rs 改动时收敛到对应模块，否则跑完整 native:test
  const nativeFiles = meaningful.filter((rel) => {
    if (rel.startsWith("shared/") || isNativeSharedDependency(rel, platform)) return true;
    if (!rel.startsWith("native/")) return false;
    if (platform === "win32" && isMacOnlyNativeRust(rel)) return false;
    if (platform === "darwin" && isWindowsOnlyNativeRust(rel)) return false;
    return true;
  });
  if (nativeFiles.length > 0) {
    const singleFilter =
      nativeFiles.length === 1
        ? nativeRustModuleFilterForFile(nativeFiles[0], platform)?.filter ?? null
        : null;
    if (singleFilter) {
      steps.push({
        label: `原生端单测 (${singleFilter})`,
        command: "npm",
        args: ["run", "native:test", "--", singleFilter],
      });
    } else {
      steps.push({
        label: "原生端单测",
        command: "npm",
        args: ["run", "native:test"],
      });
    }
  }

  return { files, steps };
}

function collectGitChangedFiles(baseRef) {
  if (baseRef) {
    const diff = spawnSync("git", ["-c", "core.quotepath=false", "diff", "--name-only", baseRef], {
      encoding: "utf8",
    });
    if (diff.error) throw diff.error;
    if (diff.status !== 0) process.exit(diff.status ?? 1);
    return diff.stdout.split(/\r?\n/).filter(Boolean);
  }
  const status = spawnSync(
    "git",
    ["-c", "core.quotepath=false", "status", "--porcelain=v1", "-uall"],
    { encoding: "utf8" },
  );
  if (status.error) throw status.error;
  if (status.status !== 0) process.exit(status.status ?? 1);
  return status.stdout
    .split(/\r?\n/)
    .filter(Boolean)
    .map((line) => {
      const payload = line.slice(3).trim();
      const arrow = payload.lastIndexOf(" -> ");
      const raw = arrow >= 0 ? payload.slice(arrow + 4) : payload;
      return raw.replace(/^"|"$/g, "");
    });
}

function parseCliArgs(argv) {
  let dryRun = false;
  let baseRef = null;
  const explicitFiles = [];
  let readingFiles = false;
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--dry-run") {
      dryRun = true;
      readingFiles = false;
    } else if (arg === "--base") {
      baseRef = argv[++i] ?? null;
      readingFiles = false;
    } else if (arg === "--files") {
      readingFiles = true;
    } else if (readingFiles) {
      explicitFiles.push(arg);
    }
  }
  return { dryRun, baseRef, explicitFiles };
}

function runCommand(step) {
  const isWinCmd = process.platform === "win32" && (step.command === "npm" || step.command === "npx");
  const cmd = isWinCmd ? `${step.command}.cmd` : step.command;
  console.log(`\n[check:changed] ▶ ${step.label}`);
  console.log(`  $ ${step.command} ${step.args.join(" ")}`);
  const result = spawnSync(cmd, step.args, {
    stdio: "inherit",
    shell: isWinCmd,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isEntrypoint) {
  const { dryRun, baseRef, explicitFiles } = parseCliArgs(process.argv.slice(2));
  const changedFiles = explicitFiles.length > 0 ? explicitFiles : collectGitChangedFiles(baseRef);
  if (changedFiles.length === 0) {
    console.log("[check:changed] 当前工作区无未提交改动；如需检查上次提交，请传 --base HEAD~1。");
    process.exit(0);
  }
  const { steps } = planChecks(changedFiles);
  if (steps.length === 0) {
    console.log("[check:changed] 仅涉及文档或非代码文件，无需运行编译与测试。");
    process.exit(0);
  }
  if (dryRun) {
    console.log("[check:changed] 计划执行以下最小检查集合：");
    for (const step of steps) {
      console.log(`  - ${step.label}: ${step.command} ${step.args.join(" ")}`);
    }
    process.exit(0);
  }
  for (const step of steps) {
    runCommand(step);
  }
  console.log("\n[check:changed] ✔ 受影响检查全部通过。");
}
