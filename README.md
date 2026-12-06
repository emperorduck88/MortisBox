<p align="center">
  <img src="./public/logo.png" alt="MortisBox Logo" width="96" height="96" />
</p>

<h1 align="center">MortisBox</h1>

<p align="center">
  <strong>Lightweight, local-first, offline, portable desktop utility hub for Windows &amp; macOS.</strong>
</p>

<p align="center">
  <strong>English</strong> | <a href="./README_zh.md">简体中文</a>
</p>

<p align="center">
  <a href="https://github.com/emperorduck88/MortisBox/releases/latest"><img src="https://img.shields.io/github/v/release/emperorduck88/MortisBox?label=Download&color=2ea44f" alt="Download Latest Release" /></a>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT" /></a>
  <img src="https://img.shields.io/badge/Tauri-v2-24C8D8?logo=tauri&logoColor=white" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Vue-3-4FC08D?logo=vuedotjs&logoColor=white" alt="Vue 3" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=black" alt="Rust" />
  <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20macOS-lightgrey" alt="Platform: Windows | macOS" />
</p>

---

## Overview

**MortisBox** is a **small-footprint, low-overhead, resource-efficient** local-first desktop utility hub built with **Tauri v2 (Rust)** and **Vue 3**, featuring **customizable global hotkeys** and a built-in **English / Chinese bilingual UI**.

It brings everyday desktop tools into one native app: **screenshots, high-FPS screen recording, and audio capture**, with **lightweight editing and export for images and local audio/video** (annotations, pinning, OCR, multi-track trimming & overlays, audio/video detachment, compression, and offline transcription) supporting **`PNG`**, **`MP4 / GIF`**, and **`M4A / MP3 / WAV`** output; alongside **clipboard history, rich-media notes, scheduled reminders, and an offline QR code generator**. Built to run 100% locally with **no accounts, no cloud sync, and no telemetry**, keeping all files in a clean, transparent local folder structure.

## Quick Install

**macOS** (Terminal — auto-detects Apple Silicon / Intel, pops up a native folder picker defaulting to `/Applications`, and avoids Gatekeeper "damaged" warning):

```bash
curl -fsSL https://raw.githubusercontent.com/emperorduck88/MortisBox/main/install.sh | bash
```

**Windows** (PowerShell — pops up a native folder picker defaulting to `Desktop\MortisBox`, installs portable edition with shortcuts; set `$env:MORTISBOX_MODE="installer"` to run `setup.exe`):

```powershell
irm https://raw.githubusercontent.com/emperorduck88/MortisBox/main/install.ps1 | iex
```

> **Manual Download**: You can also grab the installers directly from [Releases](https://github.com/emperorduck88/MortisBox/releases/latest) — on **Windows**, the **portable zip** (`*-x64-portable.zip`, unzip to any writable folder and run `MortisBox.exe`) is recommended (`setup.exe` installer is also available); on **macOS**, open the `.dmg` for your architecture and drag MortisBox to Applications.

## Screenshots

<p align="center">
  <img src="./docs/screenshots/main-workspace.jpg" alt="MortisBox Main Workspace — Clipboard History & Quick Capture" width="840" />
  <br />
  <em>Main Workspace (Warm Paper light theme) — Quick Capture sidebar &amp; Clipboard History</em>
</p>

<p align="center">
  <img src="./docs/screenshots/media-editor.jpg" alt="MortisBox Media Editor — Preview, Trim & Timed Image Overlay Export" width="840" />
  <br />
  <em>Post-Capture Media Editor (English UI) — Timeline trimming, draggable timed image overlays &amp; live output size estimation</em>
</p>

## Core Features

- **Screenshot, Pin & Native Offline OCR**
  - Global hotkey defaults to `F1` (all other hotkeys default to empty to avoid conflicts).
  - Freezes the screen at native resolution for region capture with lightweight annotations (rectangle, arrow, freehand pen, mosaic, text, eyedropper color picker).
  - Frameless always-on-top **Pin** windows with mouse-wheel zoom, `Alt` + wheel opacity adjustment, right-click menu, and `Esc` to close.
  - Zero-footprint system native offline OCR (**Windows WinRT OCR** / **macOS Apple Vision**).
- **High-FPS Screen Recording + Local Audio/Video Multi-Track Editing**
  - Fullscreen or custom region capture with dynamic FPS presets up to your monitor's refresh rate (e.g., 60 / 120 / 144 / 165 / 240 fps) and system audio + microphone capture.
  - Opens a preview editor after recording and also supports **importing local video/audio files (zero-copy streaming) for direct editing**: **timeline trimming**, **multiple video, audio, and timed image overlay tracks**, **right-click audio/video track detachment**, **instant native save**, or **downscaling (360p–4K / FPS / GIF)** with live output size estimation.
- **Audio Recording & On-Demand Offline Speech-to-Text**
  - System audio and microphone recording with a live RMS level meter and pre-save timeline trimming.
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
- **Offline QR Code Generator**
  - Dedicated QR Code tab with real-time 100% offline preview for URLs or arbitrary text, customizable error correction, colors, and export size, plus one-click copy, save PNG, or pin to screen.
- **External Mouse Scroll Reversal (macOS only)**
  - Reverses discrete physical mouse wheels via `CGEventTap` without affecting Trackpad natural scrolling, with optional horizontal wheel reversal.
- **Portable Storage & Built-in Space Manager**
  - Automatically runs in portable mode (`MortisBoxData/` next to the executable) when placed in a writable directory on Windows; prompts for a user-chosen data directory when installed in read-only locations (e.g., `/Applications` or `Program Files`).
  - Built-in **Storage** dashboard to inspect per-module disk usage, open folders, recover unsaved `temp/` recordings, or clear caches.
- **Bilingual UI & Dual Themes**
  - Built-in **English / 简体中文** language switcher and **System / Dark (Apple Graphite) / Light (Warm Paper)** themes.

## Platform Support Matrix

| Feature | Windows (10 / 11) | macOS (12.3+, Experimental) |
| :--- | :---: | :---: |
| Screenshot / Pin / Annotations | Supported (GDI + DPI aware) | Supported (Swift bridge) |
| System Native Offline OCR | Supported (`Windows.Media.Ocr`) | Supported (Apple Vision) |
| Screen Recording | Supported (FFmpeg `ddagrab`/`gdigrab` + NVENC/QSV/AMF/x264 + WASAPI; **requires FFmpeg extension**) | Experimental (`ScreenCaptureKit` + `VideoToolbox`) |
| Local Audio/Video Editing / Multi-Track / GIF | Supported (via FFmpeg extension) | Supported (via FFmpeg extension) |
| Audio Recording (System + Mic) | Supported (WASAPI via `cpal`) | Experimental (`ScreenCaptureKit` + `AVAudioEngine`) |
| Offline Speech-to-Text (ASR) | Supported (on-demand `sherpa-onnx` + SenseVoice) | Experimental (on-demand `sherpa-onnx` + SenseVoice) |
| Clipboard / Notes / Reminders / QR Code | Supported | Supported |
| External Mouse Scroll Reversal | Not applicable (hidden on Windows) | Supported (`CGEventTap`, requires Accessibility) |
| Portable Mode | Auto-enabled in writable directories | Prompts for custom data directory inside `.app` |

> **Note on macOS**: The macOS native bridge (`src-tauri/swift-bridge/MortisBoxMacBridge.swift`) is currently experimental and welcomes community testing and PRs. Because [tauri.conf.json](./src-tauri/tauri.conf.json) enables `macOSPrivateApi: true` for transparent/auxiliary window behavior, unsigned macOS builds are intended for direct/local distribution (not Mac App Store) and may require granting Screen Recording, Accessibility, and Microphone permissions in **System Settings → Privacy & Security**.

## Privacy & Local Storage

MortisBox stores all data locally in a transparent folder layout (`MortisBoxData/`) with **no telemetry and no background network requests**. The only network activity occurs when you explicitly click **Download** for an optional extension in **Settings**.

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

## License

MortisBox is released under the [MIT License](./LICENSE).
For optional runtime extensions and build-time libraries, see [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md).
