import { copyFileSync, existsSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

import { spawnCargo } from "./cargo-exec.mjs";
import { withMacBuildEnv } from "./macos-build-env.mjs";
import { repairIncompleteSherpaCache } from "./rust-cache-guard.mjs";

const CARGO_FLAGS_WITH_VALUE = new Set([
  "-p",
  "--package",
  "--bin",
  "--lib",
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

const HARNESS_FLAGS_WITH_VALUE = new Set(["--test-threads", "--skip", "--format", "--color"]);

/**
 * 解析并校验本地运行 `test:rust` 时是否带有明确的测试范围限定。
 * CI、显式 `--all-tests` 或 `SAYIT_FULL_TEST=1` 直接放行全量；
 * 本地无过滤词且无 `-p`/`--no-run` 时拒绝执行，避免误跑 1000+ 全量测试和无关子 crate。
 */
export function evaluateRustTestGuard(rawArgs, env = process.env) {
  const allowFull =
    Boolean(env.CI) ||
    env.SAYIT_FULL_TEST === "1" ||
    rawArgs.includes("--all-tests");
  const forwardArgs = rawArgs.filter((arg) => arg !== "--all-tests");
  if (allowFull) {
    return { allowed: true, forwardArgs };
  }

  let hasScope = false;
  let inHarnessArgs = false;
  for (let i = 0; i < forwardArgs.length; i += 1) {
    const arg = forwardArgs[i];
    if (!inHarnessArgs && arg === "--") {
      inHarnessArgs = true;
      continue;
    }
    if (!inHarnessArgs) {
      if (arg === "--no-run" || arg === "-p" || arg === "--package" || arg.startsWith("--package=")) {
        hasScope = true;
        if (arg === "-p" || arg === "--package") i += 1;
        continue;
      }
      if (CARGO_FLAGS_WITH_VALUE.has(arg)) {
        i += 1;
        continue;
      }
      if (arg.startsWith("-")) continue;
      // 位置参数即 cargo test 的测试名过滤词（如 `npm run test:rust -- --bin say-it mute`）。
      hasScope = true;
    } else {
      if (HARNESS_FLAGS_WITH_VALUE.has(arg)) {
        i += 1;
        continue;
      }
      if (arg.startsWith("-")) continue;
      // `--` 之后的位置参数是 libtest 过滤词。
      hasScope = true;
    }
  }

  return { allowed: hasScope, forwardArgs };
}

function copyIfChanged(source, destination) {
  const from = statSync(source);
  if (existsSync(destination)) {
    const to = statSync(destination);
    if (to.size === from.size && to.mtimeMs >= from.mtimeMs) return;
  }
  copyFileSync(source, destination);
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isEntrypoint) {
  const rawArgs = process.argv.slice(2);
  const { allowed, forwardArgs: cargoArgs } = evaluateRustTestGuard(rawArgs, process.env);
  if (!allowed) {
    console.error(
      [
        "[test:rust] 本地默认禁止无过滤词跑全量 Rust 测试（1000+ 用例与全部子 crate）。",
        "  • 按本次改动运行最小检查集：npm run check",
        "  • 指定模块或用例关键词：npm run test:rust -- --bin say-it <模块或关键词>",
        "  • 发版前或确需全量回归：npm run test:rust -- --all-tests（或 npm run check:all）",
      ].join("\n"),
    );
    process.exit(2);
  }

  repairIncompleteSherpaCache({ profile: cargoArgs.includes("--release") ? "release" : "debug" });

  // Cargo tests compile the Tauri build script, but do not create installer
  // assets. Clear sidecars so a clean checkout can run tests before they are
  // built; runtime libraries are staged by build.rs for every profile.
  const testConfig = {
    bundle: {
      active: false,
      externalBin: [],
    },
  };
  const cargoTestPrefix = ["test", "--manifest-path", "src-tauri/Cargo.toml"];
  const cargoTest = [...cargoTestPrefix, ...cargoArgs];
  const env = {
    ...withMacBuildEnv(process.env),
    TAURI_CONFIG: JSON.stringify(testConfig),
  };

  // Windows 先找应用目录再找系统目录，而系统目录里有一份旧版 onnxruntime.dll，所以运行库必须放在
  // 测试程序旁边，不能靠 PATH。测试程序的位置随 Cargo 版本变化（旧布局在 deps/，新布局在
  // build/say-it/<哈希>/out/），先只编译，按 Cargo 报告的实际路径放好运行库再运行。
  if (process.platform === "win32") {
    // `--no-run` 不接受 `--` 后传给测试可执行文件的过滤参数，预编译阶段只保留 cargo 自身参数。
    const dashDashIndex = cargoArgs.indexOf("--");
    const prebuildArgs = dashDashIndex >= 0 ? cargoArgs.slice(0, dashDashIndex) : cargoArgs;
    const buildOnly = prebuildArgs.includes("--no-run") ? [] : ["--no-run"];
    const build = spawnCargo(
      [...cargoTestPrefix, ...buildOnly, "--message-format=json-render-diagnostics", ...prebuildArgs],
      {
        stdio: ["inherit", "pipe", "inherit"],
        env,
        encoding: "utf8",
        maxBuffer: 256 * 1024 * 1024,
      },
    );
    if (build.error) throw build.error;
    if (build.status !== 0) process.exit(build.status ?? 1);
    // build.rs 把 sherpa 与 transcribe.cpp 的运行库集中放在清单目录下的 target/runtime-libs。
    const runtimeDir = path.resolve("src-tauri/target/runtime-libs");
    const runtimeLibs = readdirSync(runtimeDir);
    // Windows 路径大小写不敏感；进程工作目录盘符可能与 Cargo 返回的大写盘符不一致。
    const appManifest = path.resolve("src-tauri/Cargo.toml").toLowerCase();
    for (const line of build.stdout.split("\n")) {
      if (!line.startsWith("{")) continue;
      const message = JSON.parse(line);
      if (message.reason !== "compiler-artifact" || !message.executable) continue;
      // 应用包的每个测试程序都链接了 sherpa；子 crate 的不需要。
      if (path.resolve(message.manifest_path).toLowerCase() !== appManifest) continue;
      const testDir = path.dirname(message.executable);
      for (const name of runtimeLibs) {
        copyIfChanged(path.join(runtimeDir, name), path.join(testDir, name));
      }
    }
  }

  const result = spawnCargo(cargoTest, { stdio: "inherit", env });

  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}
