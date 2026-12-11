# Third-Party Notices

MortisBox itself is licensed under the [MIT License](./LICENSE).

MortisBox relies on open-source libraries at build time and optionally downloads standalone third-party tools/models at runtime when explicitly requested by the user. None of the runtime-downloaded binaries or models are bundled inside the MortisBox repository or installer; they are downloaded directly from upstream releases into `<MortisBoxData>/models/` and executed as separate short-lived subprocesses.

---

## 1. Optional On-Demand Runtime Extensions

### FFmpeg
- **Purpose**: Screen recording capture/encoding on Windows, media trimming, timed video image overlays, resolution/FPS downscaling, GIF export, and audio track extraction for speech-to-text.
- **Upstream Sources**:
  - Windows: [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds) (`ffmpeg-master-latest-win64-gpl.zip`)
  - macOS: [Martin Riedl FFmpeg builds](https://ffmpeg.martin-riedl.de/) (`arm64` / `amd64` release zip)
- **License**: **GNU General Public License (GPL v2 / GPL v3)** (the prebuilt binaries enable `--enable-gpl` / `--enable-version3` and GPL encoders such as `libx264`).
- **Usage Note**: FFmpeg is NOT bundled with or linked into MortisBox. Users may optionally download it via Settings or provide their own `ffmpeg` binary on `PATH` / in `<MortisBoxData>/models/ffmpeg/`. If you redistribute prebuilt FFmpeg binaries alongside a fork, you must comply with the GPL license terms.

### sherpa-onnx (Offline ASR Runtime)
- **Purpose**: Standalone offline speech-to-text CLI runner (`sherpa-onnx-offline`) invoked as a short-lived subprocess.
- **Upstream Source**: [k2-fsa/sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)
- **License**: **Apache License 2.0**

### SenseVoice-Small (Offline ASR Model Weights)
- **Purpose**: Quantized multilingual speech recognition model (`model.int8.onnx` + `tokens.txt`) used by `sherpa-onnx`.
- **Upstream Sources**:
  - Original model: [FunAudioLLM/SenseVoice](https://github.com/FunAudioLLM/SenseVoice)
  - Pre-converted ONNX package: [k2-fsa/sherpa-onnx `asr-models`](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models)
- **License**: **FunASR Model License** (see the upstream `FunAudioLLM/SenseVoice` repository for full model license terms and attribution requirements).

---

## 2. Core Build-Time Open-Source Dependencies

MortisBox is built on top of the following major open-source ecosystems (full transitive dependency lists are locked in `pnpm-lock.yaml` and `src-tauri/Cargo.lock`):

- **Tauri v2** (`tauri`, official Tauri plugins) — MIT / Apache-2.0
- **Vue 3**, **Pinia**, **Vite**, **Tailwind CSS v4** — MIT
- **Rust Crates**: `rusqlite` (MIT, bundling SQLite which is Public Domain), `tokio` (MIT), `serde` / `serde_json` (MIT / Apache-2.0), `image` (MIT / Apache-2.0), `rqrr` ((MIT / Apache-2.0) & ISC), `arboard` (MIT / Apache-2.0), `cpal` (Apache-2.0), `hound` (Apache-2.0), `reqwest` (MIT / Apache-2.0), `windows` (MIT / Apache-2.0), `zip` (MIT), `tar` (MIT / Apache-2.0), `bzip2` (MIT / Apache-2.0), `chrono` (MIT / Apache-2.0), `uuid` (MIT / Apache-2.0), `parking_lot` (MIT / Apache-2.0)
