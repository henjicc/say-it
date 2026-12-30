import { copyFileSync, existsSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { spawnCargo } from "./cargo-exec.mjs";
import { withMacBuildEnv } from "./macos-build-env.mjs";
import { repairIncompleteSherpaCache } from "./rust-cache-guard.mjs";

const REPO_ROOT = path.resolve(fileURLToPath(new URL("..", import.meta.url)));
const NATIVE_MANIFEST = "native/Cargo.toml";
const DEFAULT_TEST_THREADS = "4";

const CARGO_FLAGS_WITH_VALUE = new Set([
  "-p",
  "--package",
  "--bin",
  "--test",
  "--bench",
  "--example",
  "--features",
  "-F",
  "--target",
  "--target-dir",
  "--profile",
  "-j",
  "--jobs",
  "--color",
  "--manifest-path",
  "--message-format",
]);

function hasTestThreadsArg(args) {
  return args.some((arg) => arg === "--test-threads" || arg.startsWith("--test-threads="));
}

function resolveProfile(cargoArgs) {
  for (let i = 0; i < cargoArgs.length; i += 1) {
    const arg = cargoArgs[i];
    if (arg === "--release" || arg === "-r") return "release";
    if (arg === "--profile" && cargoArgs[i + 1]) {
      return cargoArgs[i + 1] === "dev" ? "debug" : cargoArgs[i + 1];
    }
    if (arg.startsWith("--profile=")) {
      const value = arg.slice("--profile=".length);
      if (value) return value === "dev" ? "debug" : value;
    }
  }
  return "debug";
}

/**
 * 拆分 `native:test` 参数为 Cargo 编译参数与 libtest 运行参数。
 * 未显式传入 `--test-threads` 时自动附加 `--test-threads=4`，限制并发内存与 CPU 峰值。
 */
export function parseNativeTestArgs(rawArgs = []) {
  const cargoArgs = [];
  const harnessArgs = [];
  let inHarness = false;
  let noRun = false;

  for (let i = 0; i < rawArgs.length; i += 1) {
    const arg = rawArgs[i];
    if (!inHarness && arg === "--") {
      inHarness = true;
      continue;
    }
    if (!inHarness) {
      if (arg === "--no-run") {
        noRun = true;
        cargoArgs.push(arg);
        continue;
      }
      if (CARGO_FLAGS_WITH_VALUE.has(arg)) {
        cargoArgs.push(arg);
        if (i + 1 < rawArgs.length) {
          cargoArgs.push(rawArgs[i + 1]);
          i += 1;
        }
        continue;
      }
      if (arg.startsWith("-")) {
        cargoArgs.push(arg);
        continue;
      }
      harnessArgs.push(arg);
    } else {
      harnessArgs.push(arg);
    }
  }

  if (!hasTestThreadsArg(harnessArgs)) {
    harnessArgs.push(`--test-threads=${DEFAULT_TEST_THREADS}`);
  }

  const profile = resolveProfile(cargoArgs);
  const cargoTestArgs = noRun
    ? ["test", "--manifest-path", NATIVE_MANIFEST, ...cargoArgs]
    : ["test", "--manifest-path", NATIVE_MANIFEST, ...cargoArgs, "--", ...harnessArgs];

  return {
    cargoArgs,
    harnessArgs,
    profile,
    noRun,
    cargoTestArgs,
  };
}

/** 为 macOS 运行测试补充运行库查找路径，确保 `@rpath` / 动态加载可定位 sherpa 与 onnxruntime。 */
export function buildMacNativeTestEnv(env = process.env, { repoRoot = REPO_ROOT, profile = "debug" } = {}) {
  const baseEnv = withMacBuildEnv(env);
  const posixRoot = repoRoot.replace(/\\/g, "/");
  const targetDirRaw = baseEnv.CARGO_TARGET_DIR
    ? baseEnv.CARGO_TARGET_DIR.replace(/\\/g, "/")
    : path.posix.join(posixRoot, "native/target");
  const nativeTargetRoot = path.posix.resolve(posixRoot, targetDirRaw);
  const candidates = [
    path.posix.join(posixRoot, "native/target", profile, "runtime-libs"),
    path.posix.join(nativeTargetRoot, profile, "runtime-libs"),
    path.posix.join(nativeTargetRoot, profile),
    path.posix.join(posixRoot, "native/target", profile),
    path.posix.join(posixRoot, "src-tauri/target/runtime-libs"),
    path.posix.join(posixRoot, "src-tauri/target", profile),
  ];
  // 首次构建时尚未生成 target/<profile>，提前写入查找路径以便 cargo 编译完成后直接生效。
  const uniqueDirs = Array.from(new Set(candidates));

  const mergePathList = (existing) => {
    const parts = [...uniqueDirs, ...(existing ? existing.split(":").filter(Boolean) : [])];
    return Array.from(new Set(parts)).join(":");
  };
  return {
    ...baseEnv,
    DYLD_LIBRARY_PATH: mergePathList(baseEnv.DYLD_LIBRARY_PATH),
    DYLD_FALLBACK_LIBRARY_PATH: mergePathList(baseEnv.DYLD_FALLBACK_LIBRARY_PATH),
  };
}

function copyIfChanged(source, destination) {
  const from = statSync(source);
  if (existsSync(destination)) {
    const to = statSync(destination);
    if (to.size === from.size && to.mtimeMs >= from.mtimeMs) return;
  }
  copyFileSync(source, destination);
}

function stripPrebuildArgs(cargoArgs) {
  const result = [];
  for (let i = 0; i < cargoArgs.length; i += 1) {
    const arg = cargoArgs[i];
    if (arg === "--no-run") continue;
    if (arg === "--message-format") {
      i += 1;
      continue;
    }
    if (arg.startsWith("--message-format=")) continue;
    result.push(arg);
  }
  return result;
}

function findFallbackTranscribeBinDir(profileDir) {
  const buildDir = path.join(profileDir, "build");
  if (!existsSync(buildDir)) return null;
  let newest = null;
  for (const entry of readdirSync(buildDir, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    if (entry.name.startsWith("transcribe-cpp-sys-")) {
      const binDir = path.join(buildDir, entry.name, "out", "bin");
      if (existsSync(binDir)) {
        const mtimeMs = statSync(binDir).mtimeMs;
        if (!newest || mtimeMs > newest.mtimeMs) newest = { dir: binDir, mtimeMs };
      }
    } else if (entry.name === "transcribe-cpp-sys") {
      const nestedRoot = path.join(buildDir, entry.name);
      for (const hashEntry of readdirSync(nestedRoot, { withFileTypes: true })) {
        if (!hashEntry.isDirectory()) continue;
        const binDir = path.join(nestedRoot, hashEntry.name, "out", "bin");
        if (existsSync(binDir)) {
          const mtimeMs = statSync(binDir).mtimeMs;
          if (!newest || mtimeMs > newest.mtimeMs) newest = { dir: binDir, mtimeMs };
        }
      }
    }
  }
  return newest?.dir ?? null;
}

/** 按当前 profile 返回 Windows 原生测试运行库查找目录（优先级从高到低）。 */
export function resolveWindowsRuntimeCandidateDirs({
  repoRoot = REPO_ROOT,
  nativeTargetRoot = path.join(repoRoot, "native/target"),
  profile = "debug",
  transcribeRuntimeDir = null,
} = {}) {
  return Array.from(
    new Set(
      [
        path.join(repoRoot, "native/target", profile, "runtime-libs"),
        path.join(nativeTargetRoot, profile, "runtime-libs"),
        transcribeRuntimeDir,
        path.join(nativeTargetRoot, profile),
        path.join(repoRoot, "native/target", profile),
        findFallbackTranscribeBinDir(path.join(nativeTargetRoot, profile)),
        path.join(repoRoot, "src-tauri/target/runtime-libs"),
      ].filter(Boolean),
    ),
  );
}

function stageWindowsRuntimeFiles(testDir, { repoRoot, nativeTargetRoot, profile, transcribeRuntimeDir }) {
  const testDirLower = path.resolve(testDir).toLowerCase();
  const candidateDirs = resolveWindowsRuntimeCandidateDirs({
    repoRoot,
    nativeTargetRoot,
    profile,
    transcribeRuntimeDir,
  }).filter((dir) => existsSync(dir));

  const copied = new Set();
  for (const dir of candidateDirs) {
    if (path.resolve(dir).toLowerCase() === testDirLower) continue;
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (!entry.isFile() || !entry.name.toLowerCase().endsWith(".dll")) continue;
      const key = entry.name.toLowerCase();
      if (copied.has(key)) continue;
      copyIfChanged(path.join(dir, entry.name), path.join(testDir, entry.name));
      copied.add(key);
    }
  }

  const mcpCandidates = [
    path.join(repoRoot, "src-tauri/target", profile, "sayit-mcp.exe"),
    path.join(repoRoot, "src-tauri/target/debug/sayit-mcp.exe"),
  ];
  const mcpSource = mcpCandidates.find((candidate) => existsSync(candidate));
  if (mcpSource) {
    copyIfChanged(mcpSource, path.join(testDir, "sayit-mcp.exe"));
  }
}

function runWindowsNativeTests(parsed, env) {
  const nativeTargetRoot = path.resolve(env.CARGO_TARGET_DIR || path.join(REPO_ROOT, "native/target"));
  repairIncompleteSherpaCache({
    profile: parsed.profile,
    targetRoot: nativeTargetRoot,
    env,
  });

  // Cargo 不支持 `--doc --no-run` 组合；仅显式只跑文档测试时跳过预编译阶段。
  if (!parsed.cargoArgs.includes("--doc")) {
    const prebuildArgs = stripPrebuildArgs(parsed.cargoArgs);
    const build = spawnCargo(
      [
        "test",
        "--manifest-path",
        NATIVE_MANIFEST,
        "--no-run",
        "--message-format=json-render-diagnostics",
        ...prebuildArgs,
      ],
      {
        cwd: REPO_ROOT,
        stdio: ["inherit", "pipe", "inherit"],
        env,
        encoding: "utf8",
        maxBuffer: 256 * 1024 * 1024,
      },
    );
    if (build.error) throw build.error;
    if (build.status !== 0) process.exit(build.status ?? 1);

    const nativeManifestLower = path.resolve(REPO_ROOT, NATIVE_MANIFEST).toLowerCase();
    const executables = [];
    const seenExecutables = new Set();
    let transcribeRuntimeDir = null;

    for (const line of build.stdout.split(/\r?\n/)) {
      if (!line.startsWith("{")) continue;
      const message = JSON.parse(line);
      if (
        message.reason === "build-script-executed" &&
        typeof message.package_id === "string" &&
        message.package_id.includes("transcribe-cpp-sys") &&
        typeof message.out_dir === "string"
      ) {
        const candidate = path.join(message.out_dir, "bin");
        if (existsSync(candidate)) transcribeRuntimeDir = candidate;
        continue;
      }
      if (
        message.reason !== "compiler-artifact" ||
        !message.executable ||
        message.profile?.test !== true
      ) {
        continue;
      }
      if (path.resolve(message.manifest_path).toLowerCase() !== nativeManifestLower) continue;
      const resolvedExe = path.resolve(message.executable);
      const key = resolvedExe.toLowerCase();
      if (!seenExecutables.has(key)) {
        seenExecutables.add(key);
        executables.push(resolvedExe);
      }
    }

    const stagedDirs = new Set();
    for (const executable of executables) {
      const testDir = path.dirname(executable);
      const dirKey = testDir.toLowerCase();
      if (!stagedDirs.has(dirKey)) {
        stageWindowsRuntimeFiles(testDir, {
          repoRoot: REPO_ROOT,
          nativeTargetRoot,
          profile: parsed.profile,
          transcribeRuntimeDir,
        });
        stagedDirs.add(dirKey);
      }
    }

    if (parsed.noRun) return;
  }

  // 运行库已复制到各测试程序所在目录，由 cargo test 接管执行以保留 doctest 与完整 Cargo 环境变量。
  const result = spawnCargo(parsed.cargoTestArgs, {
    cwd: REPO_ROOT,
    stdio: "inherit",
    env,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}

function runUnixNativeTests(parsed, env) {
  const nativeTargetRoot = path.resolve(env.CARGO_TARGET_DIR || path.join(REPO_ROOT, "native/target"));
  repairIncompleteSherpaCache({
    profile: parsed.profile,
    targetRoot: nativeTargetRoot,
    env,
  });
  const testEnv =
    process.platform === "darwin"
      ? buildMacNativeTestEnv(env, { repoRoot: REPO_ROOT, profile: parsed.profile })
      : env;
  const result = spawnCargo(parsed.cargoTestArgs, {
    cwd: REPO_ROOT,
    stdio: "inherit",
    env: testEnv,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isEntrypoint) {
  const parsed = parseNativeTestArgs(process.argv.slice(2));
  if (process.platform === "win32") {
    runWindowsNativeTests(parsed, process.env);
  } else {
    runUnixNativeTests(parsed, process.env);
  }
}
