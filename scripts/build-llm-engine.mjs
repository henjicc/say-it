// 构建本地大模型推理进程 sayit-llm（src-tauri/llm-engine），放到 Tauri 的 sidecar 目录。
// 它单独成进程：推理库与语音识别运行时各带一份 ggml，不能进同一个可执行文件。
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";

import { spawnCargo } from "./cargo-exec.mjs";
import { withMacBuildEnv } from "./macos-build-env.mjs";
import { canReuseSidecar, writeSidecarStamp } from "./sidecar-stamp.mjs";

export const LLM_ENGINE_BUILD_ARGS = Object.freeze([
  "build",
  "--release",
  "--locked",
  "--manifest-path",
  "src-tauri/Cargo.toml",
  "-p",
  "sayit-llm-engine",
]);

// huacnlee/cargo 强制把外部依赖构建到 <CARGO_HOME>/targets/shared-deps/<profile>/build/<crate>/<hash>/build/script/out/build，
// 叠加 llama.cpp 内嵌 ExternalProject `vulkan-shaders-gen` 的 130+ 字符子路径后，在较长 CARGO_HOME 下会超过
// Windows MSVC 260 字符路径限制（报错 C1083: 无法打开 CMakeCXXCompilerId.cpp）。此时改走 rustup 原版 cargo，
// 让构建目录落回较短的本地 target 目录。
function resolveStockCargoForLongSharedDeps() {
  if (process.platform !== "win32") return null;
  const cargoHome = process.env.CARGO_HOME || path.join(os.homedir(), ".cargo");
  if (path.join(cargoHome, "targets", "shared-deps").length <= 45) return null;
  const version = spawnSync("cargo", ["--version"], { encoding: "utf8" });
  if (version.status !== 0 || !version.stdout?.includes("huacnlee/cargo")) return null;
  const stock = spawnSync("rustup", ["which", "cargo"], { encoding: "utf8" });
  const resolved = stock.stdout?.trim();
  return stock.status === 0 && resolved ? resolved : null;
}

function main() {
  const targets = {
    win32: { built: "sayit-llm.exe", sidecar: "sayit-llm-x86_64-pc-windows-msvc.exe" },
    darwin: { built: "sayit-llm", sidecar: "sayit-llm-aarch64-apple-darwin" },
  };
  if (process.platform === "darwin" && process.arch !== "arm64") {
    throw new Error(`llm-engine: macOS 仅支持 Apple Silicon (arm64)，当前架构为 ${process.arch}。`);
  }
  const target = targets[process.platform];
  if (!target) {
    console.log("llm-engine: 目前只支持 Windows 与 macOS，已跳过。");
    process.exit(0);
  }

  const targetRoot = path.resolve(process.env.CARGO_TARGET_DIR ?? "src-tauri/target");
  const binaries = path.resolve("src-tauri/binaries");
  const outputPath = path.join(binaries, target.sidecar);
  const stampPath = path.join(targetRoot, "sidecar-stamps", `llm-engine-${process.platform}.json`);
  const reuse = canReuseSidecar({
    name: "llm-engine",
    outputPath,
    stampPath,
    inputs: ["src-tauri/llm-engine", "scripts/build-llm-engine.mjs"],
  });
  if (reuse.skip) {
    console.log(`llm-engine: 源码未变动，复用已有二进制 ${outputPath}`);
    process.exit(0);
  }

  const stockCargo = resolveStockCargoForLongSharedDeps();
  const build = () => {
    const options = { stdio: "inherit", env: withMacBuildEnv(process.env) };
    return stockCargo
      ? spawnSync(stockCargo, LLM_ENGINE_BUILD_ARGS, options)
      : spawnCargo(LLM_ENGINE_BUILD_ARGS, options);
  };

  // llama.cpp 的 Vulkan 着色器生成器是嵌套的 CMake 工程，MSBuild 并行时它的构建步骤会抢在配置步骤
  // 之前执行（报 MSB1009 项目文件不存在），安装步骤也会抢在编译完成前执行（报 file INSTALL cannot find
  // vulkan-shaders-gen.exe）。已完成的步骤会保留，原样重来通常一两次就能通过。
  let result = build();
  for (let retry = 0; retry < 3 && result.status !== 0 && process.platform === "win32"; retry += 1) {
    result = build();
  }
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);

  mkdirSync(binaries, { recursive: true });
  copyFileSync(path.join(targetRoot, "release", target.built), outputPath);
  writeSidecarStamp(stampPath, { name: "llm-engine", fingerprint: reuse.fingerprint });
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isEntrypoint) {
  main();
}
