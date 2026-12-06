<p align="center">
  <img src="./public/logo.png" alt="MortisBox Logo" width="96" height="96" />
</p>

<h1 align="center">MortisBox</h1>

<p align="center">
  <strong>极轻量、纯本地离线、绿色便携的跨平台（Windows / macOS）桌面效率工具箱。</strong>
</p>

<p align="center">
  <strong>简体中文</strong> | <a href="./README_en.md">English</a>
</p>

<p align="center">
  <a href="https://github.com/emperorduck88/MortisBox/releases/latest"><img src="https://img.shields.io/github/v/release/emperorduck88/MortisBox?label=Download&color=2ea44f" alt="下载最新版本" /></a>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT" /></a>
  <img src="https://img.shields.io/badge/Tauri-v2-24C8D8?logo=tauri&logoColor=white" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Vue-3-4FC08D?logo=vuedotjs&logoColor=white" alt="Vue 3" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=black" alt="Rust" />
  <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20macOS-lightgrey" alt="Platform: Windows | macOS" />
</p>

---

## 项目简介

**MortisBox** 是一款主打**小体积、低占用、低消耗**的轻量化本地桌面效率工具箱，基于 **Tauri v2（Rust）** 与 **Vue 3** 构建，支持**自定义全局快捷键**与**中英双语**界面。

它将日常高频工具整合于一体：支持**截图、高刷录屏与录音**，并提供**图片与本地音视频的轻量剪辑处理与导出**（涵盖标注贴图、OCR、多轨裁剪遮挡、音视频分离、压缩与离线转文字），支持保存为 **`PNG`**、**`MP4 / GIF`** 及 **`M4A / MP3 / WAV`** 等常用格式；同时内置**剪贴簿、富媒体备忘录、日程提醒与离线二维码生成**。坚持纯本地离线运行，**无账号体系、无云同步、无遥测**，所有数据均以透明可读的目录结构保存在本地。

## 一键安装

**macOS**（终端执行 —— 自动识别 Apple Silicon / Intel 芯片，弹出系统文件夹选择框默认装到 `/Applications`，且避免浏览器下载触发“已损坏”拦截）：

```bash
curl -fsSL https://raw.githubusercontent.com/emperorduck88/MortisBox/main/install.sh | bash
```

**Windows**（PowerShell 执行 —— 弹出系统文件夹选择框默认装到 `桌面\MortisBox` 绿色便携版并建快捷方式，如需安装版可先执行 `$env:MORTISBOX_MODE="installer"`）：

```powershell
irm https://raw.githubusercontent.com/emperorduck88/MortisBox/main/install.ps1 | iex
```

> **手动下载**：也可直接前往 [Releases](https://github.com/emperorduck88/MortisBox/releases/latest) 获取安装包 —— **Windows 推荐使用绿色便携版**（`*-x64-portable.zip`，解压到任意可写目录直接运行 `MortisBox.exe`，亦提供 `setup.exe` 安装版）；**macOS** 下载对应芯片的 `.dmg` 拖入应用程序即可。

## 界面预览

<p align="center">
  <img src="./docs/screenshots/main-workspace.jpg" alt="MortisBox 主工作空间 — 剪贴板历史与快捷采集" width="840" />
  <br />
  <em>主工作空间（暖米纸浅色主题）—— 快捷截图/录制侧栏与剪贴板历史管理</em>
</p>

<p align="center">
  <img src="./docs/screenshots/media-editor.jpg" alt="MortisBox 录后媒体编辑器 — 预览、时间轴裁剪与定时图片遮挡导出" width="840" />
  <br />
  <em>录后预览编辑器（英文界面）—— 时间轴裁剪、可拖拽限时图片遮挡轨道与导出体积实时预估</em>
</p>

## 核心特性

- **截图 / Pin 贴图 / 系统原生离线 OCR**
  - 默认仅绑定截图热键 `F1`（其余全局热键默认置空，避免抢占常用软件快捷键）。
  - 冻结当前屏幕原生分辨率框选，支持轻量标注（矩形 / 箭头 / 画笔 / 马赛克 / 文字 / 取色器）。
  - 独立无边框置顶 **Pin 贴图窗**，支持滚轮缩放、`Alt` + 滚轮调节透明度、右键菜单与 OCR 提字、`Esc` 关闭。
  - 零体积系统原生离线 OCR（**Windows WinRT OCR** / **macOS Apple Vision**）。
- **高刷录屏 + 本地音视频多轨剪辑 & 压缩导出**
  - 支持全屏与自定义选区录制，按显示器刷新率动态提供帧率档位（60 / 120 / 144 / 165 / 240 fps），支持系统声音与麦克风采集。
  - 支持录制后进入预览编辑窗，也支持**直接导入本地音视频文件（零拷贝流式预览）进行剪辑处理**：涵盖**时间轴裁剪**、**多视频轨 / 多音频轨 / 限时定点图片遮挡**、**视频轨右键分离音视频**、**原生秒存**，以及**降级压缩（360p–4K / 帧率 / GIF）并实时预估输出体积**。
- **录音 + 按需离线语音转文字**
  - 支持系统声音与麦克风录音、实时音频 RMS 电平条及保存前时间轴裁剪。
  - 离线转写采用按需下载 `sherpa-onnx` + `SenseVoice-Small (int8)` 独立短命子进程，转写完成立刻退出释放 100% 内存。
- **剪贴板历史（1–50 条）**
  - 支持自定义非置顶容量上限（1–50 条），记录文本、图片与复制的文件路径。
  - 超限自动淘汰最旧未置顶记录并同步删除缓存图片，支持暂停/恢复监听、置顶保护、一键转存至备忘录或创建日程提醒。
- **永久自动保存备忘录**
  - 输入防抖自动落盘，支持直接粘贴或拖入图片、音频与视频附件。
  - 支持轻量懒加载预览播放、标题/正文/标签/附件名检索，以及回收站防误删（彻底删除同步清理关联附件）。
- **日程提醒**
  - 支持一次性与周期重复（每天 / 工作日 / 每周 / 每月 / 固定分钟间隔）。
  - 内置零体积 Web Audio 合成提示音，并支持自定义本地音频铃声、置顶提醒卡片、延后提醒及休眠错过补提醒。
- **离线二维码生成**
  - 内置独立二维码标签页，输入链接或任意文本即可纯本地离线实时预览，支持自定义容错率、配色与尺寸，一键复制图片、保存 PNG 或贴图到屏幕。
- **外接鼠标滚轮反转（仅 macOS）**
  - 通过 `CGEventTap` 仅反转离散外接物理鼠标滚轮，不误伤 macOS 触控板自然滚动，可选同时反转横向滚轮。
- **绿色便携分目录存储 & 内置空间管理**
  - Windows 下置于可写目录（如 `D:\MortisBox`）时自动启用便携模式（同级创建 `MortisBoxData/`）；位于只读目录（如 `Program Files` 或 macOS `/Applications`）时引导自选数据目录。
  - 内置「存储空间」管理页，直观查看各模块占用、一键打开目录、恢复异常中断遗留的 `temp/` 录制缓存或清理缓存目录。
- **中英双语界面 & 双主题**
  - 内置 **简体中文 / English** 一键切换，以及 **跟随系统 / 深色（Apple 石墨蓝）/ 浅色（暖米纸）** 主题。

## 平台支持矩阵

| 功能模块 | Windows（10 / 11） | macOS（12.3+，实验性） |
| :--- | :---: | :---: |
| 区域截图 / 贴图 / 标注 | 支持（GDI + 高 DPI 适配） | 支持（Swift 静态桥接） |
| 系统原生离线 OCR | 支持（`Windows.Media.Ocr`） | 支持（Apple Vision） |
| 高帧率录屏 | 支持（FFmpeg `ddagrab`/`gdigrab` + NVENC/QSV/AMF/x264 + WASAPI；**需 FFmpeg 扩展**） | 实验性（`ScreenCaptureKit` + `VideoToolbox`） |
| 本地音视频剪辑 / 多轨合成 / 降级 / GIF | 支持（需 FFmpeg 扩展） | 支持（需 FFmpeg 扩展） |
| 录音（系统音 + 麦克风） | 支持（WASAPI via `cpal`） | 实验性（`ScreenCaptureKit` + `AVAudioEngine`） |
| 离线语音转文字（ASR） | 支持（按需下载 `sherpa-onnx` + SenseVoice） | 实验性（按需下载 `sherpa-onnx` + SenseVoice） |
| 剪贴板 / 备忘录 / 日程提醒 / 二维码 | 支持 | 支持 |
| 外接鼠标滚轮反转 | 不适用（Windows 端自动隐藏） | 支持（`CGEventTap`，需辅助功能权限） |
| 绿色便携模式 | 可写目录自动启用 | `.app` 包内只读，首次启动引导自选数据目录 |

> **macOS 说明**：macOS 原生桥接层（`src-tauri/swift-bridge/MortisBoxMacBridge.swift`）目前处于实验阶段，欢迎社区测试与提交 PR。由于 [tauri.conf.json](./src-tauri/tauri.conf.json) 为透明/辅助窗口能力启用了 `macOSPrivateApi: true`，未签名构建仅适用于本地或直接分发（不适用于 Mac App Store），首次运行需在「系统设置 → 隐私与安全性」中按需授予屏幕录制、辅助功能与麦克风权限。

## 隐私与本地数据目录

MortisBox 全部数据均保存在本地透明目录（`MortisBoxData/`）中，**无任何遥测上报或后台联网行为**；仅在用户于「偏好设置 → 可选扩展组件」中主动点击下载时才会访问网络。

```text
MortisBoxData/
├── temp/         # 未保存的录制母带与临时遮挡图片缓存（可一键清理）
├── thumbs/       # 图片与视频封面缩略图缓存（可一键清理）
├── clipboard/    # 剪贴板图片缓存（受 1–50 条上限约束，可一键清理）
├── notes/        # 备忘录永久媒体附件
├── screenshots/  # 保存的原生分辨率截图
├── recordings/   # 导出的 MP4 / GIF 录屏文件
├── audio/        # 保存的录音与同目录 .txt 转写文本
├── models/       # 按需下载的可选离线扩展（FFmpeg / SenseVoice 模型）
└── config/       # 本地 SQLite 数据库（mortisbox.db）与 settings.json
```

## 可选扩展组件与第三方协议说明

为保持主安装包轻量，体积较大的媒体/语音组件**不会**内置打包，用户可在「偏好设置 → 可选扩展组件」中按需下载或随时卸载：

| 扩展组件 | 预计下载体积 | 用途说明 | 上游开源协议 |
| :--- | :--- | :--- | :--- |
| **FFmpeg** | 约 140 MB（Win）/ 约 40 MB（macOS） | Windows 录屏采集编码；双端裁剪、视频图片遮挡、降级压缩、GIF 导出与音轨提取（若系统 `PATH` 已有 `ffmpeg` 也会自动识别复用） | **GPL v2 / GPL v3**（独立外部命令行程序） |
| **sherpa-onnx + SenseVoice-Small** | 约 230 MB | 离线多语种语音转文字短命子进程 | `sherpa-onnx`：**Apache-2.0**<br>`SenseVoice-Small`：**FunASR 模型协议** |

完整上游出处与第三方声明请查阅 [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md)。

## 技术栈

- **原生核心**：Tauri v2、Rust 2021、Tokio、SQLite（`rusqlite` bundled）、自定义 `mortismedia://` HTTP Range 流式协议
- **前端界面**：Vue 3（`<script setup lang="ts">`）、TypeScript、Pinia、Vite 6、Tailwind CSS v4、100% 自研零依赖基础组件与 SVG 图标
- **双端原生适配**：
  - **Windows**：`windows-rs` / WinRT（`Windows.Media.Ocr`、`AddClipboardFormatListener`、`QueryDisplayConfig`、GDI / 高 DPI 截屏、`SetWindowDisplayAffinity`）、`cpal`（WASAPI）
  - **macOS**：Swift 静态桥接库（`src-tauri/swift-bridge/MortisBoxMacBridge.swift`，由 `build.rs` 自动编译，接入 `ScreenCaptureKit`、`VideoToolbox`、`AVAudioEngine`、`Vision`、`CGEventTap`）

## 本地开发与构建

### 环境要求

- **Node.js** 20+ 与 **pnpm** 10+（可通过 `corepack enable` 启用）
- **Rust** 工具链（`rustup`）
- **Windows**：Visual Studio C++ Build Tools + WebView2（Windows 10/11 已自带）
- **macOS（12.3+）**：Xcode Command Line Tools（`xcode-select --install`，用于 `build.rs` 自动编译 `swift-bridge/MortisBoxMacBridge.swift`）

### 安装与启动

```bash
pnpm install
pnpm tauri dev
```

### 类型检查、测试与打包

```bash
# 前端类型检查与生产构建
pnpm build

# Rust 单元测试与 Clippy 检查
cd src-tauri
cargo test
cargo clippy --all-targets

# 打包发布安装包
cd ..
pnpm tauri build
```

## 开源协议

本项目采用 [MIT License](./LICENSE) 开源。
关于运行时按需下载的第三方扩展组件及编译期开源依赖的协议说明，请参阅 [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md)。
