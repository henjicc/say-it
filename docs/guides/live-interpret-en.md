# Live Interpretation (Voice-Cloned Speech-to-Speech) Quick Start

[中文版](./live-interpret-zh.md)

SayIt Live Interpretation translates your speech in real time and **speaks the translation in a voice closely matching your own timbre**, while optionally streaming synchronized bilingual captions for livestreams (OBS) or multilingual meetings (Zoom / Discord / Teams).

```mermaid
flowchart LR
  Mic["Microphone / System Audio"] --> Cloud["Alibaba DashScope LiveTranslate<br/>(Voice Cloning + Translation)"]
  Cloud --> AudioOut["Cloned Translated Voice"]
  Cloud --> CaptionOut["Bilingual Live Captions"]
  AudioOut --> OBS["OBS Dedicated Audio Source<br/>(No Virtual Cable)"]
  AudioOut --> VCable["Playback Device / Virtual Cable<br/>(Meeting App Mic)"]
  CaptionOut --> Spout["Spout2 / OBS Browser / Desktop Overlay"]
```

---

## 1. Install the Plugin & Shared API Key

1. Drag and drop the signed `official.bailian-livetranslate-*.sayit` package into SayIt, or import it via **Models → Plugins → Import**.
2. Once installed, SayIt automatically opens **More → Live Interpret**.
3. **No duplicate API key setup**: This official plugin automatically reuses your existing **Alibaba DashScope** API Key configured under **Models**. If you use a dedicated DashScope workspace, you can optionally set **Workspace ID** in the DashScope provider settings.

> **Voice modes**:
> - **Voice Clone (Lock Once)**: Captures your voice on the first utterance for lower latency—ideal for a single host.
> - **Voice Clone (Every Turn)**: Re-clones on every utterance—ideal when multiple speakers share the mic.

---

## 2. Scenario A: Streaming with OBS (Recommended, Zero Virtual Cable)

For OBS, translated audio and captions are intentionally separated so they work seamlessly whether you use **OBS Browser Captions** or Windows **Spout2** transparent texture captions:

```mermaid
flowchart LR
  SayIt["SayIt Live Interpret"] --> ObsAudio["OBS Dedicated Audio Source<br/>1×1 Transparent Browser<br/>(Control Audio via OBS)"]
  SayIt --> Captions["Live Captions<br/>Spout2 Capture / OBS Caption Source"]
  ObsAudio --> Mixer["Independent OBS Mixer Track"]
  Captions --> Canvas["OBS Video Canvas"]
```

### Steps

1. In OBS, open **Tools → WebSocket Server Settings** and enable the WebSocket server (default port `4455`).
2. In SayIt (**More → Live Interpret**):
   - Set **Output Routing** to **OBS Dedicated Audio (Recommended)**;
   - Click **Add to OBS**, enter your WebSocket password, and pick your target scene.
3. SayIt creates a 1×1 transparent browser source (`说吧!同声传译音频`) with **Control audio via OBS** enabled.
4. Enable **Sync Bilingual Captions** if you also want live captions; configure caption style and output mode (Desktop Overlay / OBS Browser / Windows Spout2) under **Subtitles → Output**.
5. Click **Start** and adjust the translated voice volume independently in the OBS Audio Mixer.

> **Tip**: Want viewers to hear only the translated voice? Mute or lower your original mic in the OBS Audio Mixer—SayIt captures your physical mic directly, so muting it in OBS won't stop translation.

---

## 3. Scenario B: Zoom / Discord / Teams (Virtual Audio Cable)

Meeting apps expect a microphone input device, so use a free virtual audio cable to bridge the translated voice:

```mermaid
flowchart LR
  Mic["Physical Microphone"] --> SayIt["SayIt Live Interpret"]
  SayIt --> VCable["Virtual Cable Output<br/>Win: CABLE Input<br/>Mac: BlackHole 2ch"]
  VCable --> Meeting["Meeting App Mic<br/>Win: CABLE Output<br/>Mac: BlackHole 2ch"]
  SayIt -.Optional Monitor.-> Headset["Headphones<br/>(Required to Prevent Echo)"]
```

### Steps

1. Install a free virtual audio device:
   - **Windows**: [VB-Cable](https://vb-audio.com/Cable/)
   - **macOS**: [BlackHole 2ch](https://existential.audio/blackhole/)
2. In SayIt (**More → Live Interpret**):
   - Set **Input Source** to your physical microphone;
   - Set **Output Routing** to **Playback Device / Virtual Cable**;
   - Set **Output Device** to `CABLE Input` (Windows) or `BlackHole 2ch` (macOS).
3. In Zoom / Discord / Teams audio settings, set **Microphone** to `CABLE Output` (Windows) or `BlackHole 2ch` (macOS).
4. Click **Start**—attendees will hear your translated speech in a voice resembling yours.

---

## 4. Tips & Troubleshooting

- **Always wear headphones when monitoring**  
  Playing translated speech through speakers lets your microphone pick it up again and causes a translation feedback loop.
- **OBS Audio Source shows "Installed (waiting)"**  
  Switch OBS to the scene containing `说吧!同声传译音频`, or open the browser source properties and uncheck **Shutdown source when not visible**.
- **Why doesn't Spout2 carry audio?**  
  Spout2 transmits GPU video textures only. Pair Spout2 captions with the **OBS Dedicated Audio Source** above to get low-latency transparent captions plus a dedicated OBS audio mixer track.
