import { copyFileSync, existsSync, readdirSync, statSync } from "node:fs";
import path from "node:path";

import { spawnCargo } from "./cargo-exec.mjs";
import { withMacBuildEnv } from "./macos-build-env.mjs";
import { repairIncompleteSherpaCache } from "./rust-cache-guard.mjs";

const cargoArgs = process.argv.slice(2);

function copyIfChanged(source, destination) {
  const from = statSync(source);
  if (existsSync(destination)) {
    const to = statSync(destination);
    if (to.size === from.size && to.mtimeMs >= from.mtimeMs) return;
  }
  copyFileSync(source, destination);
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
  // 加在用户参数之前：用户参数里可能有 `--`（之后的参数交给测试程序），也可能自带 `--no-run`。
  const buildOnly = cargoArgs.includes("--no-run") ? [] : ["--no-run"];
  const build = spawnCargo(
    [...cargoTestPrefix, ...buildOnly, "--message-format=json-render-diagnostics", ...cargoArgs],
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
