// 构建本地大模型推理进程 sayit-llm（src-tauri/llm-engine），放到 Tauri 的 sidecar 目录。
// 它单独成进程：推理库与语音识别运行时各带一份 ggml，不能进同一个可执行文件。
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import os from "node:os";
import path from "node:path";

import { spawnCargo } from "./cargo-exec.mjs";
import { withMacBuildEnv } from "./macos-build-env.mjs";
import { canReuseSidecar, writeSidecarStamp } from "./sidecar-stamp.mjs";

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

const linuxTriple =
  { x64: "x86_64-unknown-linux-gnu", arm64: "aarch64-unknown-linux-gnu" }[process.arch] ??
  null;
const targets = {
  win32: { built: "sayit-llm.exe", sidecar: "sayit-llm-x86_64-pc-windows-msvc.exe" },
  darwin: { built: "sayit-llm", sidecar: "sayit-llm-aarch64-apple-darwin" },
  linux: linuxTriple ? { built: "sayit-llm", sidecar: `sayit-llm-${linuxTriple}` } : null,
};
if (process.platform === "darwin" && process.arch !== "arm64") {
  throw new Error(`llm-engine: macOS 仅支持 Apple Silicon (arm64)，当前架构为 ${process.arch}。`);
}
if (process.platform === "linux" && !linuxTriple) {
  throw new Error(`llm-engine: Linux 仅支持 x86_64 与 aarch64，当前架构为 ${process.arch}。`);
}
const target = targets[process.platform];
if (!target) {
  console.log("llm-engine: 当前平台没有可用的构建目标，已跳过。");
  process.exit(0);
}

const targetRoot = path.resolve(process.env.CARGO_TARGET_DIR ?? "src-tauri/target");
const binaries = path.resolve("src-tauri/binaries");
const outputPath = path.join(binaries, target.sidecar);
const stampArch = process.platform === "linux" ? `-${process.arch}` : "";
const linuxVulkan = (() => {
  if (process.platform !== "linux") return false;
  const forced = process.env.SAYIT_LLM_VULKAN;
  if (forced === "0") return false;
  const vulkanSdk = process.env.VULKAN_SDK;
  const glslcCandidates = [
    process.env.VULKAN_GLSLC,
    "glslc",
    vulkanSdk && path.join(vulkanSdk, "bin", "glslc"),
  ].filter(Boolean);
  const glslcOk = glslcCandidates.some(
    (candidate) =>
      spawnSync(candidate, ["--version"], { stdio: "ignore" }).status === 0,
  );
  if (forced === "1") {
    if (!glslcOk) {
      throw new Error(
        `llm-engine: SAYIT_LLM_VULKAN=1 但找不到 glslc（已尝试：${glslcCandidates.join(", ")}）。`,
      );
    }
    return true;
  }
  const headersOk =
    existsSync("/usr/include/vulkan/vulkan.h") ||
    (vulkanSdk && existsSync(path.join(vulkanSdk, "include", "vulkan", "vulkan.h")));
  const prefixCandidates = (process.env.CMAKE_PREFIX_PATH || "")
    .split(path.delimiter)
    .filter(Boolean)
    .flatMap((prefix) => [
      path.join(prefix, "SPIRV-HeadersConfig.cmake"),
      path.join(prefix, "SPIRV-Headers", "SPIRV-HeadersConfig.cmake"),
      path.join(prefix, "share", "cmake", "SPIRV-Headers", "SPIRV-HeadersConfig.cmake"),
      path.join(prefix, "lib", "cmake", "SPIRV-Headers", "SPIRV-HeadersConfig.cmake"),
      path.join(prefix, "lib64", "cmake", "SPIRV-Headers", "SPIRV-HeadersConfig.cmake"),
    ]);
  const spirvCandidates = [
    process.env.SPIRV_HEADERS_DIR &&
      path.join(process.env.SPIRV_HEADERS_DIR, "SPIRV-HeadersConfig.cmake"),
    "/usr/share/cmake/SPIRV-Headers/SPIRV-HeadersConfig.cmake",
    "/usr/lib/cmake/SPIRV-Headers/SPIRV-HeadersConfig.cmake",
    "/usr/lib64/cmake/SPIRV-Headers/SPIRV-HeadersConfig.cmake",
    "/usr/local/share/cmake/SPIRV-Headers/SPIRV-HeadersConfig.cmake",
    vulkanSdk && path.join(vulkanSdk, "share", "cmake", "SPIRV-Headers", "SPIRV-HeadersConfig.cmake"),
    ...prefixCandidates,
  ].filter(Boolean);
  const spirvOk = spirvCandidates.some((candidate) => existsSync(candidate));
  if (!glslcOk || !headersOk || !spirvOk) return false;
  return true;
})();
const variant = process.platform === "linux" ? (linuxVulkan ? "vulkan" : "cpu") : null;
const stampVariant = variant ? `-${variant}` : "";
const stampPath = path.join(
  targetRoot,
  "sidecar-stamps",
  `llm-engine-${process.platform}${stampArch}${stampVariant}.json`,
);
const reuse = canReuseSidecar({
  name: "llm-engine",
  outputPath,
  stampPath,
  variant,
  inputs: ["src-tauri/llm-engine", "scripts/build-llm-engine.mjs"],
});
if (reuse.skip) {
  console.log(`llm-engine: 源码未变动，复用已有二进制 ${outputPath}`);
  process.exit(0);
}

const buildArgs = ["build", "--release", "--manifest-path", "src-tauri/Cargo.toml", "-p", "sayit-llm-engine"];
if (linuxVulkan) buildArgs.push("--features", "linux-vulkan");
if (process.platform === "linux") {
  console.log(`llm-engine: Linux 推理后端 = ${linuxVulkan ? "Vulkan" : "CPU"}`);
}
const stockCargo = resolveStockCargoForLongSharedDeps();
const build = () => {
  const options = { stdio: "inherit", env: withMacBuildEnv(process.env) };
  return stockCargo ? spawnSync(stockCargo, buildArgs, options) : spawnCargo(buildArgs, options);
};

// llama.cpp 的 Vulkan 着色器生成器是嵌套的 CMake 工程，MSBuild 并行时它的构建步骤会抢在配置步骤
// 之前执行（报 MSB1009 项目文件不存在），安装步骤也会抢在编译完成前执行（报 file INSTALL cannot find
// vulkan-shaders-gen.exe）。已完成的步骤会保留，原样重来通常一两次就能通过。
let result = build();
for (let retry = 0; retry < 3 && result.status !== 0 && process.platform === "win32"; retry += 1) result = build();
if (result.error) throw result.error;
if (result.status !== 0) process.exit(result.status ?? 1);

mkdirSync(binaries, { recursive: true });
copyFileSync(path.join(targetRoot, "release", target.built), outputPath);
writeSidecarStamp(stampPath, {
  name: "llm-engine",
  fingerprint: reuse.fingerprint,
  ...(variant ? { variant } : {}),
});
