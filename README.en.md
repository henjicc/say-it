<div align="center">
  <img src="docs/images/icon.png" width="96" height="96" alt="SayIt Logo">

  # SayIt

  **Free, Open-Source All-in-One AI Voice Tool · Speak, and it's written**

  <p>
    <a href="README.md">简体中文</a> | <strong>English</strong>
  </p>

  <p>
    <a href="https://sayit.henjihenji.com/?lang=en">Website</a> ·
    <a href="#-download-and-installation">Download</a> ·
    <a href="#-key-features">Features</a> ·
    <a href="#-models-and-plugins">Models &amp; Plugins</a> ·
    <a href="CHANGELOG.md">Changelog</a> ·
    <a href="https://github.com/henjicc/say-it/issues">Issues</a>
  </p>

  [![Website](https://img.shields.io/badge/Website-sayit.henjihenji.com-2563EB?style=flat-square)](https://sayit.henjihenji.com/?lang=en)
  [![Latest Release](https://img.shields.io/github/v/release/henjicc/say-it?style=flat-square&label=Latest%20Release)](https://github.com/henjicc/say-it/releases/latest)
  [![Downloads](https://img.shields.io/github/downloads/henjicc/say-it/total?style=flat-square&label=Downloads)](https://github.com/henjicc/say-it/releases)
  [![License](https://img.shields.io/github/license/henjicc/say-it?style=flat-square&label=License)](LICENSE)
  [![Stars](https://img.shields.io/github/stars/henjicc/say-it?style=flat-square&label=Stars)](https://github.com/henjicc/say-it/stargazers)

  <a href="https://www.bilibili.com/video/BV16XyAzzE3F/">
    <img src="https://i2.hdslb.com/bfs/archive/679d729f7e22fb0ed2cc98b09320c97477e43117.jpg" width="100%" alt="SayIt — Free, open-source, locally running AI voice input tool">
    <br>
    <strong>▶ Watch the SayIt Promo Video on Bilibili</strong>
  </a>

</div>

---

**SayIt** (说吧!) is a free, open-source desktop AI voice tool.

It brings together **voice dictation with smart polishing, a shake-to-summon floating orb, voice-driven selection rewriting, a screen-aware AI assistant, audio/video subtitle generation & proofing, live bilingual subtitles, and meeting transcription**—working completely offline with local models or connected to leading cloud AI services, and staying quietly in the system tray once you close the main window.

---

## ✨ Key Features

- **Speak and get ready-to-use text**: Press a hotkey and speak naturally—SayIt automatically removes filler words and stutters, adds punctuation, corrects terms using your on-screen context, and inserts polished text directly into the active input field.
- **Fully local speech recognition + custom fine-tuned polishing**:
  - Built-in offline speech recognition engines (`Cohere Transcribe 2`, `Qwen3-ASR`, `Fun-ASR-Nano`, `SenseVoice`, and more) for high-accuracy transcription even without an internet connection.
  - Paired with **`SayIt-Polish`**, our custom dictation-polishing model fine-tuned on **Qwen** (Light / Balanced / Flagship tiers) that faithfully refines spoken content without hallucinating or drifting off-topic.
- **Polished as you speak—faster than cloud LLMs**: With the local polish model enabled, speech recognition and text polishing run in parallel. Everyday short sentences appear the moment you release the key (`< 0.5 s`), and longer passages finish moments later.
- **Works with leading cloud providers too**: Built-in or one-click support for Alibaba Cloud DashScope, Volcengine, OpenAI, Anthropic, Google Gemini, DeepSeek, Kimi, Zhipu GLM, Groq, MiniMax, and OpenAI-compatible endpoints—plus extensible `.sayit` plugins to integrate any other platform.
- **Shake mouse to summon the floating orb**: Go hands-free without touching the keyboard—just shake your mouse to summon the floating orb right next to your cursor. Also supports tap-to-toggle or push-to-talk hotkeys, rapid tap invocation inside input fields, and automatic intent detection.
- **Select text and rewrite by voice**: Highlight text in any app and speak your edit request (e.g., *"Make it more formal"*, *"Translate to English"*, *"Summarize into bullet points"*) to replace it in place.
- **Screen-aware AI assistant**: Automatically reads your current screen context so you can ask questions aloud and receive answers in a lightweight floating overlay without interrupting your flow.
- **Subtitle generation, waveform proofing, and meeting notes**: Import local audio or video files to generate accurate timeline subtitles, refine them with a built-in waveform editor and transcript alignment, and export `SRT` / `VTT` in one click. Also supports live bilingual subtitles from system audio (desktop overlay / OBS) and meeting recording with summaries.
- **Simple & Pro modes with auto-updates**: Starts with an intuitive Simple mode ready out of the box, and switches to Pro mode whenever you want fine-grained control (per-app dictation presets, custom hotwords, model benchmarking, history learning). Includes automatic updates for both the app and local models, with accelerated mirrors in Mainland China.

---

## 🖼️ Screenshots

<div align="center">
  <img src="docs/images/01语音输入.jpg" width="49%" alt="Voice input view (Simple mode)">
  <img src="docs/images/02实时字幕.jpg" width="49%" alt="Live bilingual subtitles preview">
</div>

<div align="center">
  <img src="docs/images/03本地模型.jpg" width="49%" alt="Local models and cloud providers management (Pro mode)">
  <img src="docs/images/04设置.jpg" width="49%" alt="General and appearance settings (Pro mode)">
</div>

---

## 📥 Download and Installation

Use the **Direct Download (China Mirror)** links below to download the latest stable installer directly without opening the Releases page, or visit the [official website](https://sayit.henjihenji.com/?lang=en) / [GitHub Releases](https://github.com/henjicc/say-it/releases/latest) for checksums and earlier versions:

| Platform | Requirements | Installer | Download |
| --- | --- | --- | --- |
| **Windows** | Windows 10 / 11 (64-bit) | `SayIt-x64-setup.exe` | [**Direct Download (China Mirror)**](https://cnb.cool/henjicc/say-it/-/releases/download/latest/SayIt-x64-setup.exe) · [GitHub Releases](https://github.com/henjicc/say-it/releases/latest) |
| **macOS** | Apple Silicon Mac (macOS 15.5+) | `SayIt-arm64.dmg` | [**Direct Download (China Mirror)**](https://cnb.cool/henjicc/say-it/-/releases/download/latest/SayIt-arm64.dmg) · [GitHub Releases](https://github.com/henjicc/say-it/releases/latest) |

### Installation Notes

- **Windows**: Download and run the `.exe` installer. On first launch, the onboarding wizard helps you pick local offline models or cloud services based on your hardware. If prompted about WebView, install the [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/).
- **macOS**: Drag the app into your `Applications` folder. As a free, open-source project, SayIt uses free ad-hoc signing (without a paid Apple Developer certificate or notarization). On first launch, if macOS displays *"unverified developer"*, open **System Settings → Privacy & Security** and click **Open Anyway** at the bottom. If macOS says the app *"is damaged and can't be opened"* or you prefer clearing quarantine in one step, run in Terminal:

  ```bash
  xattr -cr '/Applications/说吧!.app'
  ```

  Then follow the onboarding guide to grant **Accessibility**, **Input Monitoring**, **Microphone**, and (as needed) **Screen & System Audio Recording** permissions to unlock all features.

---

## 🧩 Models and Plugins

SayIt uses a unified `.sayit` package format for both **offline local model packs** and **JavaScript provider plugins**:

- **Official Local Model Packs**: One-click downloads under **Models → Local Models** in Pro mode (or **Settings → Models → Local Models** in Simple mode), featuring resumable downloads, pause/cancel, and automatic updates. Once downloaded, everything runs fully offline. See [`model-packs/RELEASE_NOTES.md`](model-packs/RELEASE_NOTES.md) for the full catalog and file sizes.
- **JavaScript Provider Plugins (API v5)**: Drag and drop or double-click a `.sayit` file under **Models → Plugins** in Pro mode to install additional cloud ASR, translation, OCR, or LLM providers. All plugins run inside a QuickJS sandbox, with the Rust host enforcing manifest validation, Ed25519 signature checks, host allowlists, and credential boundaries.
- **Adapt New Services with an AI Agent (Recommended)**:
  - Download the complete plugin builder Skill pack (`v1.1.0`, including the API specification, connector templates, and one-command validation & signing scripts): [Download `adapt-sayit-provider-skill.zip`](https://sayit.henjihenji.com/skills/adapt-sayit-provider-skill.zip)
  - Send the archive directly to your AI Agent (such as Antigravity, Codex, or Claude Code) and ask it to install the Skill, adapt your desired service, and generate a ready-to-import `.sayit` file.
  - Project-level Skills are also included in this repository (`.agents/skills/`, `.codex/skills/`, `.claude/skills/`): [`SKILL.md`](.codex/skills/adapt-sayit-provider/SKILL.md) · [Plugin API Spec](.codex/skills/adapt-sayit-provider/references/plugin-api.md)

---

## 🚀 Quick Start

1. **Onboarding**: Launch the app and follow the setup wizard to choose local offline models or configure cloud providers, then confirm your microphone and dictation hotkey.
2. **Dictate & Polish**: Focus any text input in any app, press your hotkey (or shake your mouse to summon the floating orb), and speak—your polished text is inserted automatically.
3. **Voice Rewrite & AI Assistant**: Highlight text and speak to rewrite or translate it in place; ask a question aloud to get a screen-aware answer in a floating overlay.
4. **Subtitles & Meeting Notes**: In Simple mode, use **Subtitle Tools** to generate captions, enable live bilingual subtitles from system audio, or proofread along the waveform and export `SRT` / `VTT`; use **Audio Transcription** to record meetings and generate summaries. Switch to Pro mode for full advanced settings under **Subtitles** and **Transcription → Meeting / File / Recognition**.

---

## 💻 System Requirements

| Component | Minimum | Recommended |
| --- | --- | --- |
| **OS** | Windows 10 21H2+ (64-bit) / macOS 15.5+ (Apple Silicon) | Windows 11 / macOS 15.5+ (Apple Silicon) |
| **Memory** | 4 GB (cloud mode only) | 16 GB; 6 GB+ dedicated VRAM or 16 GB unified memory recommended for local polish models |
| **Storage** | 300 MB (excluding local models) | 2–6 GB (depending on downloaded local ASR & polish models) |
| **Hardware Acceleration** | Standard microphone | Local model inference supports Vulkan (Windows) and Metal (macOS) |

---

## 🛠️ Development and Build

Built with Tauri 2 + Rust + React.

### Prerequisites

- **Node.js** 22+ (minimum 18+) and **npm**
- **Rust** stable toolchain (2021 edition)
- **Full Windows build**: Install the Vulkan SDK and set `VULKAN_SDK`
- **Full macOS build**: Install Xcode Command Line Tools and run `brew install opus` (macOS 26 SDK is required to build the new Apple speech engine)

### Common Commands

```bash
git clone https://github.com/henjicc/say-it.git
cd say-it
npm install

# Desktop development and packaging
npm run tauri:dev      # Launch the full desktop app (frontend dev server on port 5155)
npm run ui:dev         # Start only the main window frontend
npm run tauri:build    # Build installers (output to src-tauri/target/release/bundle/)

# Website and project-level Skills
npm run site:dev       # Preview the official website locally (port 5160)
npm run site:build     # Sync Skill bundles and build static site assets (site/dist/)
npm run skills:sync    # Sync .codex / .agents / .claude Skills and rebuild the ZIP
```

### Project Structure

```text
say-it/
├── ui/                     # Desktop React frontend (adaptive Simple / Pro workbench)
├── src-tauri/              # Rust backend and native capabilities
│   ├── crates/             # overlay-core / overlay-macos native overlay crates
│   ├── llm-engine/         # Standalone local polish inference process (sayit-llm)
│   ├── context-probe/      # Windows context probe helper process
│   └── src/                # Domain services, Tauri commands, native desktop integration & QuickJS plugin runtime
├── site/                   # Official website frontend source (auto-deployed to Cloudflare Pages, https://sayit.henjihenji.com/)
├── model-packs/            # Official offline model pack manifests and release notes
├── .agents/skills/         # Project-level AI Agent Skills (auto-synced with .codex / .claude)
├── scripts/                # Build, verification, Skill sync, signing, and release scripts
└── docs/                   # Design specs, developer guides, and engineering notes
```

---

## ❓ FAQ

<details>
<summary><strong>Nothing happens when I press the dictation hotkey. What should I check?</strong></summary>

Open **Settings → General → Setup Guide → Environment Status** (or click the bottom-left status bar in Simple mode) to verify that a local speech recognition model is downloaded or a cloud service is configured, microphone access is granted (plus **Accessibility** and **Input Monitoring** on macOS), and the hotkey does not conflict with another app.

</details>

<details>
<summary><strong>macOS says "unverified developer" or "is damaged" when opening the app. How do I fix it?</strong></summary>

SayIt is free and open-source software, so macOS installers use free ad-hoc signing instead of a paid Apple Developer certificate and notarization. After dragging the app into `Applications`, open **System Settings → Privacy & Security** and click **Open Anyway** at the bottom, or run `xattr -cr '/Applications/说吧!.app'` in Terminal to remove the quarantine attribute.

</details>

<details>
<summary><strong>What hardware do local polish models require? Does it really work offline?</strong></summary>

Yes—once you download a local speech recognition model and a `SayIt-Polish` model, SayIt works completely offline. Recommended specs: `1.7B` tier: 4 GB+ VRAM; `4B` (recommended) tier: 6 GB+ VRAM or a 16 GB unified memory Apple Silicon Mac; `9B` flagship tier: 8 GB+ VRAM.

</details>

<details>
<summary><strong>What is the difference between Live Subtitles and Subtitle Generation &amp; Proofing?</strong></summary>

**Live Subtitles** captures system playback audio (loopback) or your microphone to render real-time bilingual captions on your desktop or in OBS as audio plays. **Subtitle Generation & Proofing** imports local audio or video files so you can edit captions line by line in the built-in waveform timeline editor, align transcripts, and export standard `SRT` / `VTT` files.

</details>

---

## 📄 License

This project is open source under the [GNU General Public License v3.0 (GPL-3.0)](LICENSE).

- Full third-party component licenses and open-source acknowledgments: [`src-tauri/resources/licenses/`](src-tauri/resources/licenses/)
- Full version history: [CHANGELOG.md](CHANGELOG.md)

---

<div align="center">

If SayIt helps you, please consider giving it a Star to support open source

**SayIt · Speak, and it's written**

</div>
