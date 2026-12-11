# llama.cpp 的 Vulkan 着色器生成器在 MSBuild 并行下构建失败

## 现象

`npm run llm-engine:build`（`tauri:dev`、`tauri:build` 都会先跑它）在 `llama-cpp-sys-2` 的构建脚本里失败，报下面任一错误：

- `MSB1009 项目文件不存在`、`could not load cache`；
- `file INSTALL cannot find ".../vulkan-shaders-gen-build/Release/vulkan-shaders-gen.exe": File exists.`（路径里的「说吧」显示成乱码，但不是编码问题）；
- `No CMAKE_C_COMPILER could be found` / `CMakeConfigureLog.yaml` 里 `CL.exe` 报 `error C1083: 无法打开源文件: "CMakeCXXCompilerId.cpp": No such file or directory`。

## 根因

1. **并行抢跑**：`vulkan-shaders-gen` 是 llama.cpp 内嵌的 ExternalProject，MSBuild 并行时它的配置、编译、安装步骤会互相抢跑。已完成的步骤会留在 `out/build` 里，重跑通常就能过。
2. **路径超过 260 字符**：本机若启用 `huacnlee/cargo`（强制把外部依赖编到 `<CARGO_HOME>/targets/shared-deps/<profile>/build/<crate>/<hash>/build/script/out/build`），再叠加 `vulkan-shaders-gen` 的 130+ 字符嵌套子路径，在 `<CARGO_HOME>` 较长时总长度会超过 Windows MSVC 260 字符限制（即便系统已开启 `LongPathsEnabled` 仍触发 `C1083`）。

## 什么时候会碰到

`llama-cpp-sys-2` 换了新的构建目录时才重编：改了 `[profile.release.build-override]`，或者构建脚本声明的环境变量（例如 `PATH`）变了。`tauri:dev` 与 `tauri:build` 的环境不同，会各自重编一次。

## 做法

- `scripts/build-llm-engine.mjs` 在 Windows 上检测到 `huacnlee/cargo` 且 `<CARGO_HOME>/targets/shared-deps` 路径较长（> 45 字符）时，自动改用 `rustup which cargo` 获取的原版 Cargo，让构建目录落回较短的本地 `target` 目录。
- `scripts/build-llm-engine.mjs` 在 Windows 上失败后会原样重试，最多 3 次。仍然失败时手动再跑一次 `npm run llm-engine:build`，不要删掉 `target/release/build/llama-cpp-sys-2-*`，那样会从头重编。
