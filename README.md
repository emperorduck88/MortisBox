<p align="center">
  <img src="./public/logo.png" alt="MortisBox Logo" width="96" height="96" />
</p>

<h1 align="center">MortisBox</h1>

<p align="center">
  <strong>~4–5 MB, 100% offline-first desktop toolbox — Snipaste + OBS + CapCut (lite) + Charles/Proxyman (lite) + DeskPins + Scroll Reverser + Ditto + Local MCP Server in one native app.</strong><br />
  <sub>Screenshot &amp; native OCR · High-FPS recorder &amp; multi-track mini editor · HTTP/HTTPS MITM proxy · Built-in MCP server for AI agents · Window pin (Win) · Mouse scroll reverser (macOS) · Clipboard · Notes · Reminders · Offline QR</sub>
</p>

<p align="center">
  <strong>English</strong> | <a href="./README_zh-CN.md">简体中文</a> | <a href="https://emperorduck88.github.io/MortisBox/">Website</a>
</p>

<p align="center">
  <a href="https://github.com/emperorduck88/MortisBox/releases/latest"><img src="https://img.shields.io/github/v/release/emperorduck88/MortisBox?label=Download&color=2ea44f" alt="Download Latest Release" /></a>
  <img src="https://img.shields.io/badge/Size-~3.8%20MB%20Win%20%7C%20~8.9--9.4%20MB%20macOS-0ea5e9" alt="App Size" />
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT" /></a>
  <img src="https://img.shields.io/badge/Tauri-v2-24C8D8?logo=tauri&logoColor=white" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=black" alt="Rust" />
  <img src="https://img.shields.io/badge/Vue-3-4FC08D?logo=vuedotjs&logoColor=white" alt="Vue 3" />
  <a href="https://github.com/emperorduck88/MortisBox/stargazers"><img src="https://img.shields.io/github/stars/emperorduck88/MortisBox?style=social" alt="GitHub Stars" /></a>
</p>

---

<table>
  <tr>
    <td align="center" width="33%">
      <img src="./docs/assets/demo-screenshot-ocr.gif" alt="Screenshot, Pin & Native Offline OCR" /><br />
      <sub><strong>F1 · Screenshot, Pin &amp; Native OCR</strong></sub>
    </td>
    <td align="center" width="33%">
      <img src="./docs/assets/demo-deskpin-scroll.gif" alt="DeskPins (Win) & Scroll Reverser (macOS)" /><br />
      <sub><strong>F4 · DeskPins (Win) &amp; Scroll Reverser (macOS)</strong></sub>
    </td>
    <td align="center" width="33%">
      <img src="./docs/assets/demo-video-editor.gif" alt="High-FPS Recording & Multi-Track Mini Editor" /><br />
      <sub><strong>F2 · 240fps Recorder &amp; Multi-Track Editor</strong></sub>
    </td>
  </tr>
</table>

## Why MortisBox?

Instead of running **Snipaste + OBS Studio + CapCut + Charles/Proxyman + DeskPins + Scroll Reverser + Ditto + a notes app** in the background (hundreds of MB to 1 GB+ of disk & RAM, conflicting hotkeys, accounts & telemetry), **MortisBox** combines their most-used daily workflows into a single **~4–5 MB Tauri v2 (Rust) + Vue 3** native app — **local-first, no login, zero telemetry**.

| | **MortisBox** | **Typical Multi-App / Electron Stack** |
| :--- | :--- | :--- |
| **Replaces** | **Snipaste** (screenshot/pin/OCR) + **OBS** (high-FPS capture) + **CapCut lite** (multi-track trim/overlay/GIF) + **Charles/Proxyman lite** (HTTP/HTTPS MITM proxy) + **DeskPins** (Win window pin) + **Scroll Reverser** (macOS) + **Ditto** (clipboard) + Notes &amp; Reminders | 7–8 separate apps running in tray with conflicting hotkeys |
| **Download Size** | **~3.8 MB** (Win installer) / **~4.9 MB** (Win portable) / **~8.9 MB** (macOS arm64) / **~9.4 MB** (macOS x64) | 300 MB – 1 GB+ across multiple apps |
| **Privacy & Network** | **100% offline-first**, no login, no telemetry, transparent `MortisBoxData/` folder | Cloud accounts, background sync & analytics |
| **AI Agent Integration** | **Built-in local MCP server** (opt-in, `127.0.0.1`, toggleable tool groups for AI agents) | Manual copy-paste or ad-hoc glue scripts |
| **Heavy Media / AI** | **On-demand extensions** (FFmpeg & SenseVoice ASR), isolated short-lived processes | Always bundled, heavy RAM footprint |
| **License & Portability** | **MIT open source**, true portable mode on Windows | Closed source / paid tiers / scattered app data |

## Demo Video

https://github.com/user-attachments/assets/9bf80186-b37b-4027-9d01-6de04c41f17c

> 1080p HD · 45s Full-Bleed Promo · Bilingual Subtitles &amp; Synth BGM — Highlights the ~4 MB 6-in-1 replacement (`Snipaste + OBS + CapCut lite + DeskPins + Scroll Reverser + Ditto`), `F1` smart hover capture/Pin/native OCR, `F4` Windows red-pushpin window pinning, macOS external mouse scroll reversal, `F2` 240fps recording &amp; multi-track editing, clipboard/notes/reminders/`Ctrl+Q` offline QR, and dual themes.

## Quick Install

**macOS** (Homebrew Cask — auto-detects Apple Silicon / Intel & clears Gatekeeper quarantine):

```bash
brew install --cask emperorduck88/tap/mortisbox
```

**macOS** (Terminal one-liner — no Homebrew required):

```bash
curl -fsSL https://raw.githubusercontent.com/emperorduck88/MortisBox/main/install.sh | bash
```

**Windows** (Scoop — portable with persistent `MortisBoxData/` across upgrades):

```powershell
scoop bucket add mortisbox https://github.com/emperorduck88/scoop-bucket
scoop install mortisbox/mortisbox
```

**Windows** (PowerShell one-liner — opens a native folder picker defaulting to `Desktop\MortisBox` for the portable edition; set `$env:MORTISBOX_MODE="installer"` to run `setup.exe`):

```powershell
irm https://raw.githubusercontent.com/emperorduck88/MortisBox/main/install.ps1 | iex
```

> **Manual Download**: Grab binaries directly from [Releases](https://github.com/emperorduck88/MortisBox/releases/latest) — on **Windows**, the **portable zip** (`*-x64-portable.zip`, ~4.9 MB, unzip & run `MortisBox.exe`) is recommended (`setup.exe` ~3.8 MB is also available); on **macOS**, download the `.dmg` for Apple Silicon (`aarch64`, ~8.9 MB) or Intel (`x64`, ~9.4 MB) and drag MortisBox to Applications.

## Core Features

> **Fully Customizable Global Hotkeys**: Every core action supports customizable global hotkeys (with minimal defaults like `F1`–`F4`, `Ctrl+O`, `Ctrl+Q` so they never clash with your existing workflow).

- **Screenshot, Pin & Native Offline OCR** *(Snipaste-style)*
  - Default hotkeys: `F1` screenshot, `F2` start/stop recording, `F3` show/hide main window, `F4` pin any window on Windows, `Ctrl+O` open first clipboard URL, and `Ctrl+Q` QR code (all other hotkeys default to empty to avoid conflicts).
  - Freezes the screen at native resolution for region capture with lightweight annotations (rectangle, arrow, freehand pen, mosaic, text, eyedropper color picker).
  - Frameless always-on-top **Pin** windows with mouse-wheel zoom, `Alt` + wheel opacity adjustment, right-click menu, OCR text extraction, and `Esc` to close.
  - Zero-footprint system native offline OCR (**Windows WinRT OCR** / **macOS Apple Vision**).
- **High-FPS Screen Recording + Local Audio/Video Multi-Track Editing**
  - Fullscreen or custom region capture with dynamic FPS presets up to your monitor's refresh rate (60 / 120 / 144 / 165 / 240 fps) and system audio + microphone capture.
  - Opens a preview editor after recording and also supports **importing local video/audio files (zero-copy streaming) for direct editing**: **timeline trimming**, **multiple video, audio, and timed image overlay tracks**, **right-click audio/video track detachment**, **instant native save**, or **downscaling (360p–4K / FPS / GIF)** with live output size estimation.
- **Audio Recording & On-Demand Offline Speech-to-Text**
  - System audio and microphone recording with a live RMS level meter and pre-save timeline trimming (`M4A / MP3 / WAV`).
  - Optional on-demand offline ASR powered by `sherpa-onnx` + `SenseVoice-Small (int8)` running as an isolated short-lived subprocess that exits immediately after transcription to free 100% RAM.
- **Clipboard History (1–50 Items)**
  - Configurable FIFO history limit (1–50 unpinned items) supporting text, images, and copied files.
  - Automatic pruning of oldest unpinned items and cached image files, pause/resume monitoring toggle, pinning, and one-click conversion to a Note or Reminder.
- **Permanent Auto-Save Notes**
  - Auto-saved local notes with direct drag-and-drop or clipboard paste for images, audio, and video attachments.
  - Lazy media preview playback, local search across titles/content/tags/attachment filenames, and a Trash bin that cleans up linked media files on permanent deletion.
- **Reminders**
  - One-off and recurring schedules (daily, weekdays, weekly, monthly, or custom interval).
  - Zero-footprint built-in synthesized ringtones (Web Audio API) plus custom local audio files, always-on-top alert cards, snooze options, and post-sleep catch-up.
- **Offline QR Code Generator & Scanner**
  - Dedicated QR Code tab with real-time 100% offline preview for URLs or arbitrary text, customizable error correction, colors, and export size, offline QR image/screen scanning, plus one-click copy, save PNG, or pin to screen.
- **HTTP/HTTPS MITM Capture Proxy** *(Charles / Proxyman-style, lazy-loaded)*
  - Zero overhead when off; enable it in Settings to inspect HTTP/HTTPS traffic with MITM decryption, SSE streaming capture, domain grouping, full-text search, `Ctrl+F` detail find bar, nested JSON expansion, and cURL copy/replay.
  - Supports **Map Remote / Map Local / Header / Mock** rewrite rules with before/after diff, app/URL allow & block lists, tiered memory/disk large-body caching, **mobile QR code CA certificate setup**, and safe system proxy takeover with automatic restore on exit or crash recovery.
- **Built-in Local MCP Server** *(for Cursor / Claude Code / external AI agents, opt-in)*
  - Off by default; enable in **Settings → MCP** to let Cursor / Claude Code / external AI agents call MortisBox across **5 toggleable tool groups** (network proxy, media library, notes, reminders, and read-only clipboard) over loopback HTTP (`http://127.0.0.1:18888/mcp`).
  - Secured with constant-time Bearer token auth, browser `Origin` rejection, loopback `Host` validation, and sensitive header redaction (enabled by default; replays preserve original headers) — with one-click **Copy MCP Config** JSON. See [Local MCP Server](#local-mcp-server-ai-agent-integration) below.
- **Window Always-on-Top Pinning — DeskPins-style (Windows only)**
  - Press `F4` (or click from the tray/sidebar) to activate a custom anti-aliased red pushpin cursor; click any window to pin or unpin it always-on-top (`HWND_TOPMOST`) with a subtle border indicator.
  - Automatically re-asserts topmost for Electron/NTQQ windows that drop it on drag or focus change, and cleanly restores all pinned windows on exit.
- **External Mouse Scroll Reversal — Scroll Reverser-style (macOS only)**
  - Reverses discrete physical mouse wheels via `CGEventTap` without affecting Trackpad natural scrolling, with optional horizontal wheel reversal.
- **Portable Storage & Built-in Space Manager**
  - Automatically runs in portable mode (`MortisBoxData/` next to the executable) when placed in a writable directory on Windows; prompts for a user-chosen data directory when installed in read-only locations (e.g., `/Applications` or `Program Files`).
  - Built-in **Storage** dashboard to inspect per-module disk usage, open folders, recover unsaved `temp/` recordings, or clear caches.
- **Bilingual UI, Dual Themes & Reorderable Sidebar**
  - Built-in **English / 简体中文** language switcher, **System / Dark (Apple Graphite) / Light (Warm Paper)** themes, drag-to-reorder workspace sidebar navigation, toggle-cancel `F1`/`F2` hotkeys, and flicker-free silent autostart.

## Platform Support Matrix

| Feature | Windows (10 / 11) | macOS (12.3+) |
| :--- | :---: | :---: |
| Screenshot / Pin / Annotations | Supported (GDI + DPI aware) | Supported (Swift bridge) |
| System Native Offline OCR | Supported (`Windows.Media.Ocr`) | Supported (Apple Vision) |
| Screen Recording | Supported (FFmpeg `ddagrab`/`gdigrab` + NVENC/QSV/AMF/x264 + WASAPI; **requires FFmpeg extension**) | Supported (`ScreenCaptureKit` + `VideoToolbox`) |
| Local Audio/Video Editing / Multi-Track / GIF | Supported (via FFmpeg extension) | Supported (via FFmpeg extension) |
| Audio Recording (System + Mic) | Supported (WASAPI via `cpal`) | Supported (`ScreenCaptureKit` + `AVAudioEngine`) |
| Offline Speech-to-Text (ASR) | Supported (on-demand `sherpa-onnx` + SenseVoice) | Supported (on-demand `sherpa-onnx` + SenseVoice) |
| Clipboard / Notes / Reminders / QR Code | Supported | Supported |
| HTTP/HTTPS MITM Capture Proxy | Supported (WinInet system proxy + process lookup) | Supported (`networksetup` system proxy + CA setup) |
| Local MCP Server (AI Agent Integration) | Supported (`127.0.0.1:18888/mcp`, opt-in) | Supported (`127.0.0.1:18888/mcp`, opt-in) |
| Window Always-on-Top Pinning (DeskPins-style) | Supported (`F4` red pushpin cursor + anti-drop topmost) | Not applicable (hidden on macOS) |
| External Mouse Scroll Reversal (Scroll Reverser-style) | Not applicable (hidden on Windows) | Supported (`CGEventTap`, requires Accessibility) |
| Portable Mode | Auto-enabled in writable directories | Prompts for custom data directory inside `.app` |

> **Note on macOS**: Because [tauri.conf.json](./src-tauri/tauri.conf.json) enables `macOSPrivateApi: true` for transparent/auxiliary window behavior, unsigned macOS builds are intended for direct/local distribution (not Mac App Store) and require granting Screen Recording, Accessibility, and Microphone permissions in **System Settings → Privacy & Security** on first use.

## Local MCP Server (AI Agent Integration)

MortisBox ships with an opt-in **Model Context Protocol (MCP)** server (disabled by default) that lets external AI agents — such as **Cursor**, **Claude Code**, or other MCP clients — inspect and automate most daily workflows locally over **Streamable HTTP** (`JSON-RPC 2.0`, protocol versions `2025-06-18` / `2025-03-26` / `2024-11-05`).

1. Open **Settings → MCP**, enable **Enable local MCP HTTP server**, and pick which tool groups to expose.
2. Click **Copy MCP Config** and paste it into your agent's MCP configuration:

```json
{
  "mcpServers": {
    "mortisbox": {
      "url": "http://127.0.0.1:18888/mcp",
      "headers": {
        "Authorization": "Bearer <YOUR_TOKEN>"
      }
    }
  }
}
```

| Tool Group | Exposed Capabilities |
| :--- | :--- |
| **Network Proxy** (`proxy_*`) | Status, start/stop/pause, search (with `waitMs` long-polling), inspect exchanges (paginated bodies, diff, cURL), rule groups & rules CRUD (`mock`, `map_local`, `map_remote`, `header`, `fault`), replay, filter & global fault config, running apps, clear exchanges, save body to file, exchange to note |
| **Media Library** (`media_*`) | List/search screenshots, recordings & audio (`media_list`), import local files or base64 images (`media_save`), move items into folders (`media_move`) |
| **Notes** (`notes_*`) | Search/read with pagination (`notes_list`), create/update with live UI sync (`notes_upsert`), reversible soft delete to Trash (`notes_soft_delete`) |
| **Reminders** (`reminders_*`) | List by status (`reminders_list`), create/update with live UI sync (`reminders_upsert`) |
| **Clipboard** (`clipboard_*`) | Read-only history lookup (`clipboard_list`) |

**Security by default**: binds strictly to `127.0.0.1` loopback, requires constant-time Bearer token auth, rejects browser `Origin` headers and non-loopback `Host` headers (DNS-rebinding protection), hides & rejects any disabled tool group, and masks sensitive headers (`Authorization`, `Cookie`, API keys, etc.) in tool outputs while keeping original headers for internal replays.

## Privacy & Local Storage

MortisBox stores all data locally in a transparent folder layout (`MortisBoxData/`) with **no telemetry, no login, and no cloud sync**. Network access only happens for update checks, explicitly downloading an optional extension in **Settings**, or when you actively turn on the **HTTP/HTTPS Capture Proxy** (the optional **Local MCP Server** binds strictly to `127.0.0.1` loopback).

```text
MortisBoxData/
├── temp/         # Unsaved recording masters & staged overlay previews (cleanable)
├── thumbs/       # Cached image/video thumbnails (cleanable)
├── clipboard/    # Clipboard image cache bounded by your 1–50 limit (cleanable)
├── notes/        # Permanent notes media attachments
├── screenshots/  # Saved native-resolution screenshots
├── recordings/   # Exported MP4 / GIF recordings
├── audio/        # Saved audio recordings & sidecar .txt transcripts
├── models/       # Optional on-demand extensions (FFmpeg / SenseVoice ASR)
└── config/       # SQLite database (mortisbox.db) & settings.json
```

## Optional Extensions & Third-Party Notices

To keep the main application lightweight, heavy media/AI tools are **not** bundled and can be downloaded on demand (or uninstalled anytime) in **Settings → Optional Extensions**:

| Extension | Approx. Download | Purpose | Upstream License |
| :--- | :--- | :--- | :--- |
| **FFmpeg** | ~140 MB (Win) / ~40 MB (macOS) | Windows screen capture/encoding; trimming, image overlays, downscaling, GIF export & audio extraction (or uses your system `PATH` `ffmpeg` automatically) | **GPL v2 / GPL v3** (external standalone binary) |
| **sherpa-onnx + SenseVoice-Small** | ~230 MB | Offline multilingual speech-to-text worker | `sherpa-onnx`: **Apache-2.0**<br>`SenseVoice-Small`: **FunASR Model License** |

See [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md) for full upstream links and licensing details.

## Tech Stack

- **Desktop Core**: Tauri v2, Rust 2021, Tokio, SQLite (`rusqlite` bundled), custom `mortismedia://` HTTP Range streaming protocol
- **Frontend**: Vue 3 (`<script setup lang="ts">`), TypeScript, Pinia, Vite 6, Tailwind CSS v4, 100% custom zero-dependency UI components & SVG icons
- **Platform Native Layers**:
  - **Windows**: `windows-rs` / WinRT (`Windows.Media.Ocr`, `AddClipboardFormatListener`, `QueryDisplayConfig`, GDI/HiDPI, `SetWindowDisplayAffinity`), `cpal` (WASAPI)
  - **macOS**: Swift static bridge (`src-tauri/swift-bridge/MortisBoxMacBridge.swift`) compiled via `build.rs` (`ScreenCaptureKit`, `VideoToolbox`, `AVAudioEngine`, `Vision`, `CGEventTap`)

## Local Development & Build

### Prerequisites

- **Node.js** 20+ and **pnpm** 10+ (`corepack enable`)
- **Rust** toolchain via `rustup`
- **Windows**: Visual Studio C++ Build Tools + WebView2 (pre-installed on Windows 10/11)
- **macOS (12.3+)**: Xcode Command Line Tools (`xcode-select --install`, used by `build.rs` to compile `swift-bridge/MortisBoxMacBridge.swift`)

### Install & Run

```bash
pnpm install
pnpm tauri dev
```

### Typecheck, Test & Build

```bash
# Frontend typecheck & production bundle
pnpm build

# Rust tests & lint
cd src-tauri
cargo test
cargo clippy --all-targets

# Package desktop installer
cd ..
pnpm tauri build
```

## Feedback & Community

Have an idea, bug report, or feature request?
- Start a conversation in [GitHub Discussions](https://github.com/emperorduck88/MortisBox/discussions) or open an [Issue](https://github.com/emperorduck88/MortisBox/issues).
- If MortisBox saves you RAM and disk space, consider giving it a **Star** to help others discover it!

## License

MortisBox is released under the [MIT License](./LICENSE).
For optional runtime extensions and build-time libraries, see [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md).
