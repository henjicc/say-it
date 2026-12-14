<div align="center">
  <img src="docs/images/icon.png" width="96" height="96" alt="说吧！ Logo">

  # 说吧!

  **开源免费的全能 AI 语音工具 · 说了，就写好了**

  <p>
    <strong>简体中文</strong> | <a href="README.en.md">English</a>
  </p>

  <p>
    <a href="https://sayit.henjihenji.com/">访问官网</a> ·
    <a href="#-下载与安装">立即下载</a> ·
    <a href="#-核心功能">核心功能</a> ·
    <a href="#-模型与插件扩展">模型与插件</a> ·
    <a href="CHANGELOG.md">更新日志</a> ·
    <a href="https://github.com/henjicc/say-it/issues">问题反馈</a>
  </p>

  [![Website](https://img.shields.io/badge/官网-sayit.henjihenji.com-2563EB?style=flat-square)](https://sayit.henjihenji.com/)
  [![Latest Release](https://img.shields.io/github/v/release/henjicc/say-it?style=flat-square&label=最新版本)](https://github.com/henjicc/say-it/releases/latest)
  [![Downloads](https://img.shields.io/github/downloads/henjicc/say-it/total?style=flat-square&label=下载量)](https://github.com/henjicc/say-it/releases)
  [![License](https://img.shields.io/github/license/henjicc/say-it?style=flat-square&label=许可证)](LICENSE)
  [![Stars](https://img.shields.io/github/stars/henjicc/say-it?style=flat-square&label=Stars)](https://github.com/henjicc/say-it/stargazers)

  <a href="https://www.bilibili.com/video/BV16XyAzzE3F/">
    <img src="https://i2.hdslb.com/bfs/archive/679d729f7e22fb0ed2cc98b09320c97477e43117.jpg" width="100%" alt="说吧！开源免费、本地运行的 AI 语音输入工具">
    <br>
    <strong>▶ 在 B 站观看「说吧！」宣传片</strong>
  </a>

</div>

---

**说吧！** 是一款免费开源的桌面端 AI 语音工具。

把**语音听写与智能润色、晃鼠悬浮球、选区改写、智能助手、音视频字幕生成校对、实时双语字幕与会议记录**集于一身——既可以完全离线使用本地模型，也可以随时接入主流在线模型，关掉主窗口后自动在托盘里安静待命。

---

## ✨ 核心功能

- **开口即成文，自动去口误顺句式**：按快捷键开口说话，自动识别并剔除口头语、补全标点，结合当前屏幕内容纠错后直接上屏。
- **全本地语音识别 + 独家微调润色**：
  - 内置多款离线语音识别模型（`Cohere Transcribe 2`、`Qwen3-ASR`、`Fun-ASR-Nano`、`SenseVoice` 等），断网也能高精度识别。
  - 配套基于**通义千问（Qwen）**微调的 **`SayIt-Polish`** 听写润色模型（轻量 / 均衡 / 旗舰三档），忠实整理口述内容，不胡编、不跑题。
- **边说边整理，比在线润色更快**：使用本地润色模型时，语音识别与润色整理同步推进，日常短句松手瞬间就能出字（`< 0.5 秒`），长段口述片刻成文。
- **同样支持主流在线模型**：内置或一键接入阿里云百炼、火山引擎、OpenAI、Anthropic、Google Gemini、DeepSeek、Kimi、智谱 GLM、Groq、MiniMax 等服务，也支持通过 `.sayit` 扩展自由接入更多平台。
- **晃动鼠标呼出悬浮球**：不碰键盘也能随时开口，晃一下鼠标即可在指针旁呼出悬浮球听写；同时支持快捷键点按/长按、输入框快速连击唤起与自动意图识别。
- **选中文字，开口就能改**：框选任意软件里的文字并直接说出修改要求（如「改得正式一点」「翻译成英文」「精简为要点」），处理完原地替换。
- **智能助手，看屏即答**：自动理解当前屏幕内容，直接开口提问，答案通过轻量浮窗贴近显示，不打断正在做的事。
- **字幕生成与波形校对**：导入本地音视频即可自动生成精准时间轴字幕，内置波形编辑器、文稿对齐与一键导出 `SRT` / `VTT`；同时支持电脑声音实时双语字幕（桌面 / OBS）与会议录音纪要。
- **简易 / 专业双模式与自动更新**：默认提供上手即用的简易界面，需要细调时一键切换专业模式（分软件听写方案、热词词库、模型对比、历史学习）；支持软件与本地模型自动检查更新，国内镜像优先下载。

---

## 🖼️ 界面预览

<div align="center">
  <img src="docs/images/01语音输入.jpg" width="49%" alt="语音输入界面（简易模式）">
  <img src="docs/images/02实时字幕.jpg" width="49%" alt="实时双语字幕预览界面">
</div>

<div align="center">
  <img src="docs/images/03本地模型.jpg" width="49%" alt="本地模型与在线供应商管理界面（专业模式）">
  <img src="docs/images/04设置.jpg" width="49%" alt="通用与外观设置界面（专业模式）">
</div>

---

## 📥 下载与安装

点击下方链接即可直接下载最新正式版安装包（无需跳转 Releases 页面），也可前往 [官网](https://sayit.henjihenji.com/) 或 [GitHub Releases](https://github.com/henjicc/say-it/releases/latest) 查看历史版本与校验文件：

| 平台 | 适用环境 | 安装包 | 下载地址 |
| --- | --- | --- | --- |
| **Windows** | Windows 10 / 11（64 位） | `SayIt-x64-setup.exe` | [**国内加速直链**](https://cnb.cool/henjicc/say-it/-/releases/download/latest/SayIt-x64-setup.exe) · [GitHub 直链](https://github.com/henjicc/say-it/releases/latest/download/SayIt-x64-setup.exe) |
| **macOS** | Apple 芯片 Mac（macOS 15.5+） | `SayIt-arm64.dmg` | [**国内加速直链**](https://cnb.cool/henjicc/say-it/-/releases/download/latest/SayIt-arm64.dmg) · [GitHub 直链](https://github.com/henjicc/say-it/releases/latest/download/SayIt-arm64.dmg) |

### 安装说明

- **Windows**：下载 `.exe` 安装包按向导安装即可。首次启动会自动进入配置引导，按电脑配置选择本地离线模型或在线模型。如遇 WebView 提示，请安装 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。
- **macOS**：将应用拖入「应用程序」文件夹。本项目为免费开源软件，采用开源免费 ad-hoc 签名（不含付费 Apple Developer 证书与公证）；首次打开如提示「无法验证开发者」，请前往「系统设置 → 隐私与安全性」底部点击「仍要打开」；如提示「已损坏，无法打开」或希望一步放行，请在终端执行：

  ```bash
  xattr -cr /Applications/说吧！.app
  ```

  随后按引导授予「辅助功能」「输入监控」「麦克风」以及（按需）「屏幕与系统音频录制」权限即可使用全部功能。

---

## 🧩 模型与插件扩展

说吧！通过统一的 `.sayit` 扩展包格式同时承载**离线本地模型包**与 **JavaScript 供应商插件**：

- **官方本地模型包**：在专业模式「模型 → 本地模型」（或简易模式「设置 → 模型 → 本地模型」）一键下载（支持断点续传、暂停/取消与自动更新），下载后完全离线运行；完整模型清单与体积见 [`model-packs/RELEASE_NOTES.md`](model-packs/RELEASE_NOTES.md)。
- **JavaScript 供应商插件（API v5）**：在专业模式「模型 → 插件」拖入或双击 `.sayit` 文件即可安装新的在线语音识别、翻译、OCR 或大模型供应商；所有插件均在 QuickJS 沙箱内运行，由 Rust 宿主强制校验清单、Ed25519 签名、主机白名单与凭据边界。
- **用 AI Agent 自动适配新服务（推荐）**：
  - 直接下载完整插件开发 Skill 包（`v1.1.0`，含接口规范、连接器模板与一键校验签名脚本）：[下载 `adapt-sayit-provider-skill.zip`](https://sayit.henjihenji.com/skills/adapt-sayit-provider-skill.zip)
  - 下载后发给你的 AI Agent（如 Antigravity、Codex、Claude Code 等），让它帮你安装 Skill 并自动适配想用的服务、产出可直接导入的 `.sayit` 文件。
  - 仓库内已同步提供项目级 Skill（`.agents/skills/`、`.codex/skills/`、`.claude/skills/`）：[`SKILL.md`](.codex/skills/adapt-sayit-provider/SKILL.md) · [插件接口规范](.codex/skills/adapt-sayit-provider/references/plugin-api.md)

---

## 🚀 快速上手

1. **首次引导**：启动后按引导选择本地离线模型或配置常用在线服务，确认麦克风与听写快捷键。
2. **听写与润色**：在任意软件输入框按下快捷键（或晃动鼠标呼出悬浮球）直接开口说话，说完自动润色上屏。
3. **选区改写与智能助手**：框选一段文字说话即可原地改写/翻译；直接开口提问即可结合当前屏幕内容获得浮窗回答。
4. **字幕校对与会议记录**：简易模式下在「字幕工具」生成字幕、开启系统内录双语实时字幕或对照波形精修并导出 `SRT` / `VTT`，在「录音转写」录制会议并生成纪要；切换专业模式后还可在「字幕」「转写 → 会议 / 文件 / 识别」使用完整高级配置。

---

## 💻 系统要求

| 项目 | 最低要求 | 推荐配置 |
| --- | --- | --- |
| **操作系统** | Windows 10 21H2+（64 位） / macOS 15.5+（Apple 芯片） | Windows 11 / macOS 15.5+（Apple 芯片） |
| **内存** | 4 GB（仅在线模式） | 16 GB；本地润色模型建议 6 GB+ 独立显存或 16 GB 统一内存 |
| **存储空间** | 300 MB（不含本地模型） | 2～6 GB（按需下载本地识别与润色模型） |
| **硬件加速** | 普通麦克风 | 本地模型推理支持 Vulkan（Windows）与 Metal（macOS） |

---

## 🛠️ 开发与构建

本项目基于 Tauri 2 + Rust + React 构建。

### 环境要求

- **Node.js** 22+（最低 18+）与 **npm**
- **Rust** 稳定版工具链（2021 edition）
- **Windows 完整构建**：安装 Vulkan SDK 并配置 `VULKAN_SDK`
- **macOS 完整构建**：安装 Xcode Command Line Tools 与 `brew install opus`（构建 Apple 新语音引擎需 macOS 26 SDK）

### 常用命令

```bash
git clone https://github.com/henjicc/say-it.git
cd say-it
npm install

# 桌面端开发与打包
npm run tauri:dev      # 启动完整桌面应用（前端固定端口 5155）
npm run ui:dev         # 仅启动主界面前端
npm run tauri:build    # 构建安装包（输出至 src-tauri/target/release/bundle/）

# 官网与项目级 Skill
npm run site:dev       # 启动官网本地预览（端口 5160）
npm run site:build     # 同步 Skill 包并构建官网静态产物（site/dist/）
npm run skills:sync    # 同步项目内 .codex / .agents / .claude Skill 并重新打包 ZIP
```

### 项目结构

```text
say-it/
├── ui/                     # 桌面端 React 前端（简单 / 专业自适应工作台）
├── src-tauri/              # Rust 后端与原生能力
│   ├── crates/             # overlay-core / overlay-macos 原生悬浮窗库
│   ├── llm-engine/         # 独立本地润色推理进程 sayit-llm
│   ├── context-probe/      # Windows 上下文探针进程
│   └── src/                # 领域服务、Tauri 命令、桌面原生交互与 QuickJS 插件运行时
├── site/                   # 官方宣传页纯前端源码（自动部署至 Cloudflare Pages，https://sayit.henjihenji.com/）
├── model-packs/            # 官方离线模型包清单与发布说明
├── .agents/skills/         # 项目级 AI Agent Skill（与 .codex / .claude 自动同步）
├── scripts/                # 构建、校验、Skill 同步、签名与发布脚本
└── docs/                   # 设计规范、开发手册与工程经验沉淀
```

---

## ❓ 常见问题

<details>
<summary><strong>按快捷键说话没有反应怎么办？</strong></summary>

打开「设置 → 通用 → 使用引导 → 环境状态」（简易模式下也可直接点击左下角状态栏）检查：是否已下载本地识别模型或配置好在线服务；系统是否已授予麦克风权限（macOS 还需「辅助功能」与「输入监控」权限）；快捷键是否与其他软件冲突。

</details>

<details>
<summary><strong>macOS 打开安装包提示「无法验证开发者」或「已损坏」怎么办？</strong></summary>

说吧！是免费开源软件，macOS 安装包使用免费 ad-hoc 签名，未购买付费 Apple Developer 证书与公证。拖入「应用程序」后可在「系统设置 → 隐私与安全性」底部点击「仍要打开」，或在终端执行 `xattr -cr /Applications/说吧！.app` 清除隔离属性后即可正常打开。

</details>

<details>
<summary><strong>本地润色模型需要什么配置？断网真的能用吗？</strong></summary>

下载好本地识别模型与 `SayIt-Polish` 润色模型后可完全断网使用。`1.7B` 档建议 4 GB+ 显存，`4B` 推荐档建议 6 GB+ 显存或 16 GB 统一内存 Apple 芯片 Mac，`9B` 旗舰档建议 8 GB+ 显存。

</details>

<details>
<summary><strong>实时字幕和字幕生成校对有什么区别？</strong></summary>

实时字幕支持采集系统播放声（Loopback）或麦克风，边听边在桌面或 OBS 输出实时双语字幕；字幕生成校对用于导入本地音视频文件，在内置波形时间轴编辑器中逐句精修、文稿对齐并导出标准 `SRT` / `VTT`。

</details>

---

## 📄 许可证

本项目基于 [GNU General Public License v3.0 (GPL-3.0)](LICENSE) 开源。

- 第三方组件完整许可与开源致谢见 [`src-tauri/resources/licenses/`](src-tauri/resources/licenses/)。
- 完整版本变更记录见 [CHANGELOG.md](CHANGELOG.md)。

---

<div align="center">

如果「说吧！」帮到了你，欢迎点一颗 Star 支持开源

**说吧！ · 说了，就写好了**

</div>
