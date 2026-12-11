<div align="center">
  <img src="docs/images/icon.png" width="100" height="100" alt="说吧！ Logo">

  # 说吧！

  **按键说话，秒变文字；打开字幕，看见每一句话。**

  <p>
    <a href="#-下载">下载</a> ·
    <a href="#-使用指南">使用指南</a> ·
    <a href="#-供应商插件与模型包">插件与模型包</a> ·
    <a href="CHANGELOG.md">更新日志</a> ·
    <a href="https://github.com/henjicc/say-it/issues">问题反馈</a>
  </p>

  [![Latest Release](https://img.shields.io/github/v/release/henjicc/say-it?style=flat-square&label=最新版本)](https://github.com/henjicc/say-it/releases/latest)
  [![Downloads](https://img.shields.io/github/downloads/henjicc/say-it/total?style=flat-square&label=下载量)](https://github.com/henjicc/say-it/releases)
  [![License](https://img.shields.io/github/license/henjicc/say-it?style=flat-square&label=许可证)](LICENSE)
  [![Stars](https://img.shields.io/github/stars/henjicc/say-it?style=flat-square&label=Stars)](https://github.com/henjicc/say-it/stargazers)

</div>

---

## 📖 项目介绍

说吧！是一款面向 Windows 与 macOS 的桌面端语音输入与字幕工作台，基于 Tauri 2 + Rust + React 构建。它同时支持**本地离线模型**与**多家在线供应商**，覆盖按键/悬浮球听写、上下文智能润色与 AI 语音助手、实时双语字幕与 OBS 输出、会议双轨录制与转写、音视频字幕编辑与文稿对齐，并提供可选的 Windows 内置 AI 输入法（Beta）及 `.sayit` 供应商插件/模型包扩展体系。

## 🧩 供应商插件与模型包

说吧！通过统一的 `.sayit` 扩展包格式同时承载**无代码本地模型包**与 **JavaScript 供应商插件**：

- **官方本地模型包**：可在「模型与密钥 → 本地模型」一键在线下载（支持断点续传、暂停/取消与自动检查更新），也支持拖入或双击本地 `.sayit` 包离线导入；下载后完全本地运行、不消耗云端额度。
- **JavaScript 供应商插件**：可在「模型与密钥 → 插件」安装以扩展新的在线语音识别、翻译或大模型服务；应用会校验插件包清单、签名与权限边界，由 Rust 后端统一管理音频、网络与凭据。
- 开发工作流与打包签名规范：[`adapt-sayit-provider`](.codex/skills/adapt-sayit-provider/SKILL.md) · [插件接口规范](.codex/skills/adapt-sayit-provider/references/plugin-api.md)

## ✨ 2.0.0 版本亮点

- **本地离线 + 在线多供应商双轨识别**：支持本地 Qwen3-ASR（0.6B / 1.7B）、Cohere Transcribe 2（2B / Nano，带 10ms 词级时间轴）、Fun-ASR-Nano、SenseVoice、Paraformer Online 与 macOS Apple 系统语音；同时内置阿里云百炼、火山引擎等在线供应商，并可通过 `.sayit` 插件自由扩展。
- **听写智能整理与语音助手**：可选本地整理模型（SayIt-Polish 1.7B / 4B / 9B）或在线大模型自动去口水词、补标点、按当前软件屏幕文字/截图上下文纠错；支持自动意图识别、选区改写/翻译/问答，以及按软件或快捷键独立生效的听写方案与本地规则兜底。
- **多方式唤起与原生低占用悬浮窗**：支持全局快捷键（点按/长按）、悬浮球、鼠标晃动与输入框快速连击唤起；听写胶囊、悬浮球、实时字幕条与助手回答窗均采用原生渲染，关闭主窗口后退居托盘低占用运行。
- **实时双语字幕、OBS 输出与会议记录**：支持采集麦克风或系统播放声音（Loopback），实时输出原文与译文至桌面悬浮窗或 OBS Browser Source；会议记录支持人声与系统声双轨同步录制、自动转写与纪要生成。
- **音视频转写、字幕编辑与文稿对齐**：导入本地音视频即可转出纯文本或时间轴字幕，内置波形时间轴编辑器、文稿自动对齐与 SRT 导出。
- **可选内置「说吧输入法」（Windows · Beta）**：默认关闭、在专业模式按需启用，融合独立 TSF 外壳、`librime`、屏幕上下文动态热词与专属 0.6B 轻量本地模型实现原生候选条重排、Tab 续写与错拼纠错。
- **应用内自动检查更新**：支持软件本体与本地模型统一检查更新，支持正式版 / 测试版双通道切换，优先国内镜像并自动回退 GitHub，强制 Ed25519 清单验签与 SHA-256 校验。

## 🖼️ 界面预览

<div align="center">
  <img src="docs/images/01语音输入.jpg" width="49%" alt="语音输入界面">
  <img src="docs/images/02实时字幕.jpg" width="49%" alt="实时字幕界面">
</div>

<div align="center">
  <img src="docs/images/04设置.jpg" width="49%" alt="设置界面">
</div>

## 📥 下载

<div align="center">

### 最新版本

[![下载最新版本](https://img.shields.io/github/v/release/henjicc/say-it?style=for-the-badge&label=下载最新版本&color=blue)](https://github.com/henjicc/say-it/releases/latest)

[查看全部版本与更新记录](https://github.com/henjicc/say-it/releases)

</div>

### 下载方式

| 平台 | 文件类型 | 下载地址 |
|---|---|---|
| Windows（x64） | `SayIt_<version>_x64-setup.exe`（NSIS 安装包） | [前往最新版本](https://github.com/henjicc/say-it/releases/latest) |
| macOS（Apple Silicon） | `SayIt_<version>_arm64.dmg` | [前往最新版本](https://github.com/henjicc/say-it/releases/latest) |
| macOS（Intel） | `SayIt_<version>_x64.dmg` | [前往最新版本](https://github.com/henjicc/say-it/releases/latest) |
| Linux | — | 计划中 |

### 安装说明

- **Windows**：下载 `.exe` 安装包并运行，按向导完成安装。首次启动会自动进入引导，可按硬件选择本地离线模型或配置在线供应商。
- **macOS**：支持 macOS 15.5 及以上，提供 Apple Silicon（`arm64`）与 Intel（`x64`）安装包。安装包采用开源免费 ad-hoc 签名（不含付费 Apple Developer 证书与公证）；拖入「应用程序」后首次打开如提示「无法验证开发者」，请前往「系统设置 → 隐私与安全性」底部点击「仍要打开」；如提示「已损坏，无法打开」或希望一步清除隔离属性，请在终端执行：

  ```bash
  xattr -cr /Applications/说吧！.app
  ```

  按引导授予「辅助功能」「输入监控」「麦克风」以及（按需）「屏幕与系统音频录制」权限即可使用全部功能。
- **Linux**：暂未支持，详见[路线图](#-路线图)。

> Windows 启动时遇到 WebView 相关错误，可尝试安装 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。

## 目录

- [说吧！](#说吧)
  - [📖 项目介绍](#-项目介绍)
  - [🧩 供应商插件与模型包](#-供应商插件与模型包)
  - [✨ 2.0.0 版本亮点](#-200-版本亮点)
  - [🖼️ 界面预览](#️-界面预览)
  - [📥 下载](#-下载)
    - [最新版本](#最新版本)
    - [下载方式](#下载方式)
    - [安装说明](#安装说明)
  - [目录](#目录)
  - [🚀 使用指南](#-使用指南)
    - [语音输入与智能处理](#语音输入与智能处理)
    - [实时字幕与会议记录](#实时字幕与会议记录)
    - [字幕转写与文稿对齐](#字幕转写与文稿对齐)
    - [本地模型、热词与插件](#本地模型热词与插件)
  - [📝 更新日志](#-更新日志)
  - [💻 系统要求](#-系统要求)
    - [支持平台](#支持平台)
  - [🧩 技术栈](#-技术栈)
  - [🛠️ 开发指南](#️-开发指南)
    - [环境要求](#环境要求)
    - [获取源码](#获取源码)
    - [安装依赖](#安装依赖)
    - [启动开发环境](#启动开发环境)
    - [构建项目](#构建项目)
  - [📁 项目结构](#-项目结构)
  - [🗺️ 路线图](#️-路线图)
  - [❓ 常见问题](#-常见问题)
  - [📄 许可证](#-许可证)

## 🚀 使用指南

### 语音输入与智能处理

1. 首次启动按引导选择「离线模式」「在线服务」或「自由组合」，下载所需本地模型或填入供应商 API Key，并选好麦克风与快捷键。
2. 将光标定位到任意输入框，按下全局快捷键（支持点按切换或长按说话）、点击悬浮球、晃动鼠标或在输入框内快速连击即可开始说话。
3. 在「语音输入 → 智能处理」中开启大模型润色与屏幕上下文感知，按需开启「自动识别意图」或在「听写方案」中按软件/快捷键独立配置处理策略；「本地规则」作为最终文本的确定性兜底。
4. Windows 专业模式用户可在「语音输入 → 输入法（Beta）」中按需启用内置说吧输入法（默认关闭）。

### 实时字幕与会议记录

1. 打开「实时字幕」，选择识别模型与声音来源（麦克风或本机播放声音 Loopback）。
2. 按需开启双语翻译、调整字幕样式，并选择输出到原生桌面字幕条或 OBS Browser Source。
3. 在「转写 → 会议」中可同时录制麦克风与系统播放声音，停止后自动转写并可一键生成会议纪要。

### 字幕转写与文稿对齐

1. 打开「转写 → 文件」导入本地音视频，选择带时间戳的识别模型即可生成纯文本或时间轴字幕。
2. 在内置字幕编辑器中可结合波形缩放、跳转播放、拆分、合并、插入、删除并导出 SRT。
3. 已有讲稿或旁白稿时，使用「文稿对齐」将识别时间轴与现成文稿自动对齐并导出。

### 本地模型、热词与插件

- 在「模型与密钥 → 本地模型」一键下载或管理离线语音识别、听写整理与标点模型，支持三态启用/常驻控制与断点续传。
- 在「模型与密钥 → 供应商 / 用途」统一管理各家 API Key、模型可见性与各功能默认模型。
- 在「热词与上下文」维护全局唯一一份热词表与上下文模板，按模型能力自动下发或同步云端词表。
- 在「模型与密钥 → 插件」安装 `.sayit` 供应商插件包（支持拖入窗口或双击导入）；卸载插件会同步清理其配置与登录数据。

## 📝 更新日志

完整更新记录见 [CHANGELOG.md](CHANGELOG.md)。GitHub Releases 与应用内更新弹窗会自动展示对应版本的更新日志。

## 💻 系统要求

| 项目 | 最低要求 | 推荐配置 |
|---|---|---|
| 操作系统 | Windows 10 21H2 及以上 / macOS 15.5 及以上 | Windows 11 / macOS 15.5+（Apple Silicon 或 Intel） |
| 内存 | 4 GB（仅在线模式） | 8 GB 及以上；本地大模型整理建议 16 GB 或 6 GB+ 独立显存 |
| 存储空间 | 300 MB（不含本地模型） | 2～6 GB（按需下载本地识别与整理模型） |
| 其他 | 麦克风设备 | 独立降噪麦克风；本地加速需支持 Vulkan（Windows）或 Metal（macOS） |

### 支持平台

- [x] Windows（x64）
- [x] macOS（Apple Silicon `arm64` & Intel `x64`）
- [ ] Linux（计划中）

## 🧩 技术栈

- **应用框架**：Tauri 2（主窗口按需销毁退居托盘 + 原生悬浮窗渲染）
- **前端框架**：React 19 + TypeScript + Vite 6 + Tailwind CSS 4 + Zustand
- **后端语言**：Rust（2021 edition，Cargo workspace 含 `overlay-core`、`overlay-macos`、`llm-engine`）
- **音频处理**：cpal（采集）、nnnoiseless（RNNoise 降噪）、ebur128（响度分析）、自研 DSP
- **语音识别与本地推理**：`sherpa-onnx`（ONNX CPU）、`transcribe.cpp`（GGUF，Vulkan/Metal）、`llama.cpp`（独立 `sayit-llm` 整理/重排进程）、Apple 系统语音助手、`@henjicc/ai-sdk` + QuickJS 供应商插件运行时
- **桌面与输入法**：Windows 原生 Win32 / Direct2D / SendInput / UIA、`librime` + 独立 TSF 外壳（Windows Beta）、macOS AppKit / CoreGraphics / Vision OCR / ScreenCaptureKit

## 🛠️ 开发指南

### 环境要求

- Node.js：22 及以上（最低 18+）
- Rust 工具链：稳定版（2021 edition）
- 包管理器：npm
- **Windows 本地完整构建**：安装 Vulkan SDK 并设置 `VULKAN_SDK`（用于构建 `transcribe.cpp` 与 `sayit-llm`）
- **macOS 本地完整构建**：安装 Xcode Command Line Tools 与 Homebrew Opus（`brew install opus`）；构建 Apple 新语音引擎需要 macOS 26 SDK

### 获取源码

```bash
git clone https://github.com/henjicc/say-it.git
cd say-it
```

### 安装依赖

```bash
npm install
```

### 启动开发环境

```bash
# 仅前端界面（不含 Tauri 后端能力）
npm run ui:dev

# 完整桌面应用（推荐）
npm run tauri:dev
```

> 前端开发端口固定为 `5155`，与 `tauri.conf.json` 中的 `devUrl` 对应，请勿占用。

### 构建项目

```bash
npm run tauri:build
```

构建产物位于：

```text
Windows: src-tauri/target/release/bundle/nsis/
macOS:   src-tauri/target/release/bundle/dmg/
```

## 📁 项目结构

```text
say-it/
├── ui/                     # 前端 React 应用（简单/专业自适应工作台）
│   └── src/
│       ├── components/     # 通用 UI 组件、布局骨架与引导
│       ├── views/          # 功能页面（语音输入、实时字幕、转写、历史、模型与设置）
│       ├── features/       # 业务控制器与领域交互
│       ├── store/          # Zustand 状态投影
│       └── lib/            # Tauri 命令与事件封装
├── src-tauri/              # Rust 后端与桌面原生能力
│   ├── crates/             # overlay-core / overlay-macos 原生悬浮窗库
│   ├── llm-engine/         # 独立本地整理与重排推理进程 sayit-llm
│   ├── context-probe/      # Windows 上下文探针进程
│   └── src/
│       ├── application/    # 听写、字幕、转写、会议、智能处理、更新器等领域服务
│       ├── commands/       # Tauri 命令契约
│       ├── desktop/        # 原生悬浮窗、音频采集、托盘、剪贴板与注入
│       ├── ime/            # 可选内置说吧输入法大脑（librime / IPC / AI 重排）
│       └── providers/      # 内置供应商、模型包与 QuickJS 插件运行时
├── model-packs/            # 官方本地模型包描述与发布说明
├── ime-packs/              # Windows 输入法二进制与词库校验清单
├── scripts/                # 构建、校验、镜像发布与本地签名脚本
├── docs/                   # 项目文档与工程经验沉淀
├── README.md
├── CHANGELOG.md
└── LICENSE
```

## 🗺️ 路线图

- [x] Windows & macOS 双平台原生桌面版
- [x] 本地离线识别与整理模型包体系（一键下载 / 断点续传 / 自动更新）
- [x] 语音输入（快捷键 / 悬浮球 / 手势 / 连击）与上下文智能处理
- [x] 实时双语字幕、OBS 输出与会议双轨录制转写
- [x] 音视频字幕转写、波形编辑器与文稿对齐
- [x] `.sayit` 供应商插件体系与多模型对比
- [x] Windows 内置说吧输入法（Beta）
- [x] 应用内双通道自动检查更新与国内镜像分发
- [ ] macOS 内置输入法支持
- [ ] Linux 平台支持

## ❓ 常见问题

<details>
<summary><strong>按快捷键说话没有反应怎么办？</strong></summary>

请打开「设置 → 通用 → 环境状态」检查：是否已下载本地识别模型或配置在线供应商 API Key；系统是否已授予麦克风权限（macOS 还需辅助功能/输入监控权限）；快捷键是否与其他软件冲突（可在设置中更换）。

</details>

<details>
<summary><strong>macOS 打开安装包提示「无法验证开发者」或「已损坏」怎么办？</strong></summary>

说吧！是免费开源软件，macOS 安装包采用开源 ad-hoc 签名，不使用付费 Apple Developer 证书与公证。将应用拖入「应用程序」后首次尝试打开，若提示「无法验证开发者」，前往「系统设置 → 隐私与安全性」底部点击「仍要打开」；若提示「已损坏」或想一步放行，在终端执行 `xattr -cr /Applications/说吧！.app` 清除隔离属性后即可正常打开。

</details>

<details>
<summary><strong>实时字幕为什么可以选择“输出设备”而不只是麦克风？</strong></summary>

实时字幕支持采集系统正在播放的声音（Loopback），而不仅仅是麦克风输入，因此可以为视频、网课和线上会议生成实时字幕，无需外放让麦克风“听”。

</details>

<details>
<summary><strong>字幕转写和实时字幕应该怎么选？</strong></summary>

实时字幕适合边听边看、追求即时反馈；字幕转写适合导入本地音视频文件后再精修结果、导出字幕或继续做文稿对齐。

</details>

<details>
<summary><strong>Windows 启动报 WebView 相关错误怎么办？</strong></summary>

请安装 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) 后重试。

</details>

## 📄 许可证

本项目采用 [GNU General Public License v3.0 (GPL-3.0)](LICENSE) 开源许可证。

- Windows 可选内置输入法接入壳衍生自 [rime/weasel](https://github.com/rime/weasel)（GPL-3.0），对应修改源码独立维护于 [henjicc/sayit-weasel](https://github.com/henjicc/sayit-weasel)。
- 第三方组件完整许可声明见 [`src-tauri/resources/licenses/`](src-tauri/resources/licenses/)。

---

<div align="center">

如果这个项目对你有帮助，可以给它一个 Star。

**说吧！ · 说了就写好了**

</div>
