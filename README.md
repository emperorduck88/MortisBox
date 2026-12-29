<p align="center">
  <img src="./public/logo.png" alt="MortisBox Logo" width="96" height="96" />
</p>

<h1 align="center">MortisBox</h1>

<p align="center">
  <strong>Your desktop toolbox. Your AI’s toolbox, too.</strong><br />
  Extract text from screenshots, trim recordings into GIFs, search clipboard history and debug HTTP APIs on Windows and macOS.<br />
  Enable the local <a href="#local-mcp-server-ai-agent-integration">MCP server</a> to let your AI client organize recordings, find notes or set reminders.
</p>

<p align="center">
  <strong>English</strong> | <a href="./README_zh-CN.md">简体中文</a> | <a href="https://emperorduck88.github.io/MortisBox/">Website</a>
</p>

<p align="center">
  <a href="https://github.com/emperorduck88/MortisBox/releases/latest"><img src="https://img.shields.io/github/v/release/emperorduck88/MortisBox?label=Download&color=2ea44f" alt="Download Latest Release" /></a>
  <img src="https://img.shields.io/badge/Size-~4%E2%80%936%20MB-0ea5e9" alt="~4–6 MB" />
  <a href="#local-mcp-server-ai-agent-integration"><img src="https://img.shields.io/badge/MCP-Server%20Built--in-7354cc" alt="Built-in MCP server" /></a>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT" /></a>
  <a href="https://github.com/emperorduck88/MortisBox/stargazers"><img src="https://img.shields.io/github/stars/emperorduck88/MortisBox?style=social" alt="GitHub Stars" /></a>
</p>

<p align="center">
  <strong><a href="https://github.com/emperorduck88/MortisBox/releases/latest">Download for Windows / macOS</a></strong> · <a href="#quick-install">Quick Install</a> · <a href="https://emperorduck88.github.io/MortisBox/offline-ocr/">Offline OCR</a> · <a href="https://emperorduck88.github.io/MortisBox/clipboard-history/">Clipboard history</a>
</p>

| [Turn a recording into a GIF](https://emperorduck88.github.io/MortisBox/screen-to-gif/) | [Manage notes with MCP](https://emperorduck88.github.io/MortisBox/mcp-server/) |
| :---: | :---: |
| ![Turn a recording into a GIF](./docs/assets/guide-record.gif) | ![Manage notes with MCP](./docs/assets/guide-mcp-notes.gif) |

Install FFmpeg from Settings to record on Windows or to edit and export GIFs on either platform.

If MortisBox saves you time, a **Star** at the top of this page helps others find it.

### Full 60-second tour

https://github.com/user-attachments/assets/9e50950b-fb30-4d9f-85b7-b3227deef5d4

<p align="center">60-second animated tour · Capture and OCR, recording and editing, advanced QR editing, and AI agents using MCP to inspect traffic, mock requests and responses, update notes and set reminders</p>

## Why MortisBox?

Press F1 to grab a screenshot or pick a color. Press F2 to record a walkthrough, then trim it down to a GIF. Clipboard history, notes and reminders are in the same desktop app.

| | MortisBox | Separate apps |
| :--- | :--- | :--- |
| Everyday tools | One place to set shortcuts for screenshots, recordings, editing and clipboard history | Configure shortcuts and resolve conflicts app by app |
| Download | **~4–6 MB** | Separate downloads and installers |
| AI agents | Built-in MCP server with individually selectable tool groups | Integration varies by app |
| Debugging | Capture traffic, mock requests and responses, replay requests and compare pinned images | Switch between proxy, screenshot and recording tools |
| Privacy and storage | Local-first, no login, zero telemetry and a portable Windows build | Separate settings and data folders |
| Optional extensions | Download FFmpeg and SenseVoice offline transcription on demand | Bundling varies by app |

## Let your AI agent use MortisBox

In **Settings → MCP**, enable the local server, choose the tool groups to share and click **Copy MCP Config**. Connect an MCP client such as Cursor, Claude Code or Codex, then try these prompts.

| Ask your agent | MortisBox tools it can use |
| :--- | :--- |
| Find the JSON I copied a few minutes ago. | Search clipboard history with read-only access |
| Move today’s recordings to the Product Demo folder. | Search and organize the media library |
| Remind me to check the deployment tomorrow at 3 PM. | Create a local reminder |
| Find the last orders request that returned 500 and save the key details in a note. | Inspect requests and responses and write notes |
| Mock requests and responses for the staging product list. Match page one and return 20 products. | Match a request and return a custom response |

The server is off by default and listens only on loopback. Your AI client may send results to its model provider. Enable only the groups you need.

[MCP setup and permissions](#local-mcp-server-ai-agent-integration) · [Quick install](#quick-install)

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

> **[Download manually](https://github.com/emperorduck88/MortisBox/releases/latest)** · On Windows, unzip `*-x64-portable.zip` and run `MortisBox.exe`, or use `setup.exe`. On macOS, choose the Apple Silicon (`aarch64`) or Intel (`x64`) `.dmg` and drag MortisBox to Applications.

## Core Features

> **Fully Customizable Global Hotkeys**: Every core action supports customizable global hotkeys (with minimal defaults like `F1`–`F4`, `Ctrl+O`, `Ctrl+Q` so they never clash with your existing workflow).

- **Screenshot, Pin & Native Offline OCR** *(Snipaste-style)*
  - Default hotkeys: `F1` screenshot, `F2` start/stop recording, `F3` show/hide main window, `F4` pin any window on Windows, `Ctrl+Shift+C` clipboard history (`Cmd+Shift+C` on macOS), `Ctrl+O` open first clipboard URL, and `Ctrl+Q` QR code (all other hotkeys default to empty to avoid conflicts).
  - Freezes the screen at native resolution for region capture with lightweight annotations (rectangle, arrow, freehand pen, mosaic, text, eyedropper color picker).
  - **Scrolling screenshots** — Press F1, select the scrolling content, and click **Scroll**. Scroll down once the preview appears. Keep fixed bars outside the selection and scroll back slightly if alignment fails. The preview shows the whole image with the visible area outlined in blue. Click the preview or press the screenshot shortcut again to open the image editor in the main window. The image editor supports Ctrl + wheel zoom from the center, vertical wheel scrolling, and Ctrl + 0 to reset the view. The limit is 50 megapixels, with a maximum of 32,768 pixels per side.
  - Frameless always-on-top **Pin** windows with mouse-wheel zoom, `Alt` + wheel opacity adjustment, right-click menu, OCR text extraction, and `Esc` to close.
  - Zero-footprint system native offline OCR (**Windows WinRT OCR** / **macOS Apple Vision**).
- **High-FPS Screen Recording + Local Audio/Video Multi-Track Editing**
  - Fullscreen or custom region capture with dynamic FPS presets up to your monitor's refresh rate (60 / 120 / 144 / 165 / 240 fps) and system audio + microphone capture.
  - Opens a preview editor after recording and also supports **importing local video/audio files (zero-copy streaming) for direct editing**: **timeline trimming**, **multiple video, audio, and timed image overlay tracks**, **right-click audio/video track detachment**, **instant native save**, or **downscaling (360p–4K / FPS / GIF)** with live output size estimation.
- **Audio Recording & On-Demand Offline Speech-to-Text**
  - System audio and microphone recording with a live RMS level meter and pre-save timeline trimming (`M4A / MP3 / WAV`).
  - Optional on-demand offline ASR powered by `sherpa-onnx` + `SenseVoice-Small (int8)` running as an isolated short-lived subprocess that exits immediately after transcription to free 100% RAM.
- **Clipboard History (1–200 Items)**
  - Configurable FIFO history limit (1–200 unpinned items) supporting text, images, and copied files.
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
  - Supports **Map Remote / Map Local / Header / request and response mocking** rewrite rules with before/after diff, app/URL allow & block lists, tiered memory/disk large-body caching, **mobile QR code CA certificate setup**, and safe system proxy takeover with automatic restore on exit or crash recovery.
- **Built-in Local MCP Server** *(for Cursor / Claude Code / external AI agents, opt-in)*
  - Off by default; enable in **Settings → MCP** to let Cursor / Claude Code / external AI agents call MortisBox across **toggleable tool groups** (network proxy, media library, notes, reminders, and read-only clipboard) over loopback HTTP (`http://127.0.0.1:18888/mcp`).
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

## For frontend developers

- **Compare a design with the page.** Press F1 to capture and pin the design. Hold Alt and scroll to adjust opacity while checking spacing, colors and alignment.
- **Test API behavior.** Switch environments with Map Remote, mock requests and responses to test empty and error states, or inspect SSE events to debug streaming output.
- **Report a bug.** Press F2 to record the steps, then trim and export a GIF for the issue.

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

[![MortisBox MCP server on Glama](https://glama.ai/mcp/servers/emperorduck88/MortisBox/badges/score.svg)](https://glama.ai/mcp/servers/emperorduck88/MortisBox)

MortisBox ships with an opt-in **Model Context Protocol (MCP)** server (disabled by default) that lets external AI agents — such as **Cursor**, **Claude Code**, or other MCP clients — call the enabled tools over **Streamable HTTP** (`JSON-RPC 2.0`, protocol versions `2025-06-18` / `2025-03-26` / `2024-11-05`).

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
> **Data sharing** · The MCP server runs locally. Your client may send tool results to its model provider. Request and response bodies can contain sensitive data. Use test data and enable only the groups you need.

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
├── clipboard/    # Clipboard image cache bounded by your 1–200 limit (cleanable)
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
