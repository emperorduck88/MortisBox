<p align="center">
  <img src="./public/logo.png" alt="MortisBox Logo" width="96" height="96" />
</p>

<h1 align="center">MortisBox</h1>

<p align="center">
  <strong>仅约 4–5 MB、纯本地优先的跨平台全能工具箱 —— Snipaste + OBS + 剪映轻量版 + Charles/Proxyman 轻量版 + DeskPins + Scroll Reverser + Ditto + 本地 MCP 服务多合一。</strong><br />
  <sub>截图贴图与原生 OCR · 高刷录屏与多轨剪辑 · HTTP/HTTPS 抓包代理 · 内置 MCP 服务（支持 AI Agent 调用）· 窗口置顶图钉（Win）· 鼠标滚轮反转（macOS）· 剪贴板 · 备忘录 · 提醒 · 离线二维码</sub>
</p>

<p align="center">
  <a href="./README.md">English</a> | <strong>简体中文</strong> | <a href="https://emperorduck88.github.io/MortisBox/">官网主页</a>
</p>

<p align="center">
  <a href="https://github.com/emperorduck88/MortisBox/releases/latest"><img src="https://img.shields.io/github/v/release/emperorduck88/MortisBox?label=Download&color=2ea44f" alt="下载最新版本" /></a>
  <img src="https://img.shields.io/badge/体积-~3.8%20MB%20Win%20%7C%20~8.9--9.4%20MB%20macOS-0ea5e9" alt="应用体积" />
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
      <img src="./docs/assets/demo-screenshot-ocr.gif" alt="截图贴图与系统原生离线 OCR" /><br />
      <sub><strong>F1 · 悬停截图、贴图与原生离线 OCR</strong></sub>
    </td>
    <td align="center" width="33%">
      <img src="./docs/assets/demo-deskpin-scroll.gif" alt="Win 窗口图钉置顶与 macOS 滚轮反转" /><br />
      <sub><strong>F4 · Win 窗口置顶与 macOS 滚轮反转</strong></sub>
    </td>
    <td align="center" width="33%">
      <img src="./docs/assets/demo-video-editor.gif" alt="高刷录屏与多轨轻量剪辑" /><br />
      <sub><strong>F2 · 240fps 录屏与多轨轻量剪辑</strong></sub>
    </td>
  </tr>
</table>

## 为什么选择 MortisBox？

日常办公与开发调试常常要同时挂着 **Snipaste + OBS Studio + 剪映 + Charles/Proxyman + DeskPins + Scroll Reverser + Ditto + 便签软件**，动辄占用几百 MB 到上 GB 硬盘与后台内存，还伴随快捷键冲突和登录/遥测。**MortisBox** 基于 **Tauri v2（Rust）** 与 **Vue 3** 构建，将这些高频能力浓缩进一个 **~4–5 MB** 的纯本地原生应用里——**无账号、无云同步、零遥测**，MIT 开源免费。

| 对比维度 | **MortisBox** | **传统多软件 / Electron 方案** |
| :--- | :--- | :--- |
| **一站式替代** | **Snipaste**（截图/贴图/OCR）+ **OBS**（高刷录屏）+ **剪映轻量版**（多轨裁剪/遮挡/分离/GIF）+ **Charles/Proxyman 轻量版**（HTTP/HTTPS 抓包代理）+ **DeskPins**（Win 窗口图钉置顶）+ **Scroll Reverser**（macOS 滚轮反转）+ **Ditto**（剪贴板）+ 备忘录与提醒 | 7–8 个独立软件常驻后台，快捷键易冲突 |
| **安装包体积** | **~3.8 MB**（Win 安装版）/ **~4.9 MB**（Win 绿色便携版）/ **~8.9 MB**（macOS arm64）/ **~9.4 MB**（macOS x64） | 多个软件合计 300 MB – 1 GB+ |
| **隐私与联网** | **100% 纯本地离线**，无登录、无遥测，数据目录 `MortisBoxData/` 清晰可读 | 需注册登录、后台云同步与统计上报 |
| **AI Agent 接入** | **内置本地 MCP 服务**（默认关闭，仅监听 `127.0.0.1`，支持按分组开关供 AI 直接调用） | 需手动复制粘贴或自行编写胶水脚本 |
| **重型媒体 / AI** | **按需下载扩展**（FFmpeg 与 SenseVoice 离线转文字），独立短命子进程用完即释 | 强制打包内置，常驻内存占用高 |
| **开源与便携** | **MIT 开源**，Windows 解压即用真便携模式 | 闭源 / 付费订阅 / 数据散落系统目录 |

## 视频演示

https://github.com/user-attachments/assets/9bf80186-b37b-4027-9d01-6de04c41f17c

> 1080p HD · 45 秒高满屏快节奏宣传片 · 中英双语字幕 + 轻科技感 BGM —— 演示「~4 MB 替代 6 款软件（Snipaste + OBS + 剪映轻量版 + DeskPins + Scroll Reverser + Ditto）」、`F1` 智能窗口悬停截图/贴图/原生 OCR、`F4` Win 红图钉窗口置顶、macOS 滚轮反转、`F2` 240fps 录屏与多轨分离剪辑、剪贴板/备忘录/提醒/`Ctrl+Q` 离线二维码扫码及深浅双主题切换。

## 一键安装

**Windows**（Scoop —— 自动持久化保留 `MortisBoxData/` 数据目录）：

```powershell
scoop bucket add mortisbox https://github.com/emperorduck88/scoop-bucket
scoop install mortisbox/mortisbox
```

**Windows**（PowerShell 一键脚本 —— 弹出系统文件夹选择框默认装到 `桌面\MortisBox` 绿色便携版并建快捷方式，如需安装版可先执行 `$env:MORTISBOX_MODE="installer"`）：

```powershell
irm https://raw.githubusercontent.com/emperorduck88/MortisBox/main/install.ps1 | iex
```

**macOS**（Homebrew Cask —— 自动识别 Apple Silicon / Intel 并自动清除未签名隔离属性）：

```bash
brew install --cask emperorduck88/tap/mortisbox
```

**macOS**（终端一键脚本 —— 无需 Homebrew）：

```bash
curl -fsSL https://raw.githubusercontent.com/emperorduck88/MortisBox/main/install.sh | bash
```

> **手动下载**：也可直接前往 [Releases](https://github.com/emperorduck88/MortisBox/releases/latest) 获取安装包 —— **Windows 推荐使用绿色便携版**（`*-x64-portable.zip`，约 4.9 MB，解压到任意可写目录直接运行 `MortisBox.exe`，亦提供约 3.8 MB 的 `setup.exe` 安装版）；**macOS** 下载对应芯片的 `.dmg`（Apple Silicon 约 8.9 MB / Intel 约 9.4 MB）拖入应用程序即可。

## 核心特性

> **全功能支持自定义全局快捷键**：所有核心功能均可自由绑定或清空全局快捷键（默认仅启用 `F1`–`F4`、`Ctrl+O`、`Ctrl+Q`，避免抢占常用软件热键）。

- **截图 / Pin 贴图 / 系统原生离线 OCR**（类似 Snipaste）
  - 默认绑定截图 `F1`、录制 `F2`、呼出/隐藏主窗口 `F3`、窗口图钉置顶 `F4`（Win）、打开剪贴板首个网址 `Ctrl+O`、二维码 `Ctrl+Q`（其余全局热键默认置空，避免抢占常用软件快捷键）。
  - 冻结当前屏幕原生分辨率框选，支持轻量标注（矩形 / 箭头 / 画笔 / 马赛克 / 文字 / 取色器）。
  - 独立无边框置顶 **Pin 贴图窗**，支持滚轮缩放、`Alt` + 滚轮调节透明度、右键菜单与 OCR 提字、`Esc` 关闭。
  - 零体积系统原生离线 OCR（**Windows WinRT OCR** / **macOS Apple Vision**）。
- **高刷录屏 + 本地音视频多轨剪辑 & 压缩导出**
  - 支持全屏与自定义选区录制，按显示器刷新率动态提供帧率档位（60 / 120 / 144 / 165 / 240 fps），支持系统声音与麦克风采集。
  - 支持录制后进入预览编辑窗，也支持**直接导入本地音视频文件（零拷贝流式预览）进行剪辑处理**：涵盖**时间轴裁剪**、**多视频轨 / 多音频轨 / 限时定点图片遮挡**、**视频轨右键分离音视频**、**原生秒存**，以及**降级压缩（360p–4K / 帧率 / GIF）并实时预估输出体积**。
- **录音 + 按需离线语音转文字**
  - 支持系统声音与麦克风录音、实时音频 RMS 电平条及保存前时间轴裁剪（支持导出 `M4A / MP3 / WAV`）。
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
- **离线二维码生成与扫码**
  - 内置独立二维码标签页，输入链接或任意文本即可纯本地离线实时预览，支持自定义容错率、配色与尺寸、离线识别二维码图片，一键复制图片、保存 PNG 或贴图到屏幕。
- **HTTP/HTTPS 抓包代理（类似 Charles / Proxyman，按需懒加载）**
  - 未启用时零开销；开启后支持 MITM HTTPS 解密、SSE 流式抓包、域名分组、全文搜索、`Ctrl+F` 详情查找、嵌套 JSON 展开以及 cURL 复制与重放。
  - 内置 **Map Remote / Map Local / Header / Mock** 重写规则与前后 Diff 对比、应用/URL 允许与屏蔽列表、内存/磁盘分档大包缓存、**手机扫码安装 CA 证书**，并支持自动接管系统代理与退出/崩溃自动还原。
- **内置本地 MCP 服务（供外部 AI Agent 调用，按需开启）**
  - 默认关闭；在「偏好设置 → MCP」开启后，通过本地回环地址（`http://127.0.0.1:18888/mcp`）供 Cursor / Claude Code 等外部 AI Agent 直接调用 **5 大可开关工具分组**（网络抓包代理、媒体库、备忘录、提醒、只读剪贴板）。
  - 默认启用常量时间 Bearer Token 鉴权、拒绝浏览器 `Origin` 与非回环 `Host`（防 DNS 重绑定）、敏感请求头自动脱敏（重放仍保留原头），并支持一键「复制 MCP 配置」。详见下方 [本地 MCP 服务](#本地-mcp-服务ai-agent-接入)。
- **任意窗口置顶（类似 DeskPins，仅 Windows）**
  - 按 `F4`（或托盘/侧栏点击）切换抗锯齿红色图钉光标，点击任意窗口即可一键置顶或取消置顶（`HWND_TOPMOST`），并带置顶边框高亮提示。
  - 自动守护防 Electron / NTQQ 等应用拖动或切焦时意外丢失置顶，程序退出时自动还原所有窗口状态。
- **外接鼠标滚轮反转（类似 Scroll Reverser，仅 macOS）**
  - 通过 `CGEventTap` 仅反转离散外接物理鼠标滚轮，不误伤 macOS 触控板自然滚动，可选同时反转横向滚轮。
- **绿色便携分目录存储 & 内置空间管理**
  - Windows 下置于可写目录（如 `D:\MortisBox`）时自动启用便携模式（同级创建 `MortisBoxData/`）；位于只读目录（如 `Program Files` 或 macOS `/Applications`）时引导自选数据目录。
  - 内置「存储空间」管理页，直观查看各模块占用、一键打开目录、恢复异常中断遗留的 `temp/` 录制缓存或清理缓存目录。
- **中英双语界面、双主题与侧栏拖拽排序**
  - 内置 **简体中文 / English** 一键切换、**跟随系统 / 深色（Apple 石墨蓝）/ 浅色（暖米纸）** 主题，支持工作区侧边栏拖拽排序、`F1`/`F2` 二次按下切换取消/隐藏，以及静默开机自启不闪主窗。

## 平台支持矩阵

| 功能模块 | Windows（10 / 11） | macOS（12.3+） |
| :--- | :---: | :---: |
| 区域截图 / 贴图 / 标注 | 支持（GDI + 高 DPI 适配） | 支持（Swift 静态桥接） |
| 系统原生离线 OCR | 支持（`Windows.Media.Ocr`） | 支持（Apple Vision） |
| 高帧率录屏 | 支持（FFmpeg `ddagrab`/`gdigrab` + NVENC/QSV/AMF/x264 + WASAPI；**需 FFmpeg 扩展**） | 支持（`ScreenCaptureKit` + `VideoToolbox`） |
| 本地音视频剪辑 / 多轨合成 / 降级 / GIF | 支持（需 FFmpeg 扩展） | 支持（需 FFmpeg 扩展） |
| 录音（系统音 + 麦克风） | 支持（WASAPI via `cpal`） | 支持（`ScreenCaptureKit` + `AVAudioEngine`） |
| 离线语音转文字（ASR） | 支持（按需下载 `sherpa-onnx` + SenseVoice） | 支持（按需下载 `sherpa-onnx` + SenseVoice） |
| 剪贴板 / 备忘录 / 日程提醒 / 二维码 | 支持 | 支持 |
| HTTP/HTTPS 抓包代理（MITM） | 支持（WinInet 系统代理 + 进程反查） | 支持（`networksetup` 系统代理 + CA 证书引导） |
| 本地 MCP 服务（AI Agent 接入） | 支持（`127.0.0.1:18888/mcp`，按需开启） | 支持（`127.0.0.1:18888/mcp`，按需开启） |
| 任意窗口置顶（类似 DeskPins） | 支持（`F4` 红色图钉光标 + 防掉置顶守护） | 不适用（macOS 端自动隐藏） |
| 外接鼠标滚轮反转（类似 Scroll Reverser） | 不适用（Windows 端自动隐藏） | 支持（`CGEventTap`，需辅助功能权限） |
| 绿色便携模式 | 可写目录自动启用 | `.app` 包内只读，首次启动引导自选数据目录 |

> **macOS 说明**：由于 [tauri.conf.json](./src-tauri/tauri.conf.json) 为透明/辅助窗口能力启用了 `macOSPrivateApi: true`，未签名构建仅适用于本地或直接分发（不适用于 Mac App Store），首次运行需在「系统设置 → 隐私与安全性」中按需授予屏幕录制、辅助功能与麦克风权限。

## 本地 MCP 服务（AI Agent 接入）

MortisBox 内置按需启用的 **Model Context Protocol（MCP）** 本地服务（默认关闭），基于 **Streamable HTTP**（`JSON-RPC 2.0`，支持协议版本 `2025-06-18` / `2025-03-26` / `2024-11-05`），让 **Cursor**、**Claude Code** 等外部 AI Agent 直接检索并调用项目中的大部分高频功能。

1. 打开 **偏好设置 → MCP**，开启「启用本地 MCP HTTP 服务」，按需开关要暴露的工具分组。
2. 点击 **复制 MCP 配置**，粘贴到客户端 MCP 配置中即可接入：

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

| 工具分组 | 暴露能力 |
| :--- | :--- |
| **网络代理抓包**（`proxy_*`） | 状态与启停/暂停、搜索（支持 `waitMs` 长轮询）、详情（正文分页、Diff、cURL）、规则分组与规则增删改（`mock` / `map_local` / `map_remote` / `header` / `fault`）、重放请求、过滤与全局故障注入配置、运行中进程列表、清空抓包、响应体落盘、抓包转存备忘录 |
| **媒体库**（`media_*`） | 检索截图/录屏/录音列表（`media_list`）、导入本地文件或 base64 图片（`media_save`）、移动到文件夹（`media_move`） |
| **备忘录**（`notes_*`） | 分页查询与检索（`notes_list`）、创建/更新并实时同步界面（`notes_upsert`）、软删除进回收站（`notes_soft_delete`） |
| **提醒**（`reminders_*`） | 按状态查询（`reminders_list`）、创建/更新并实时同步界面（`reminders_upsert`） |
| **剪贴板**（`clipboard_*`） | 只读查询历史记录（`clipboard_list`） |

**默认安全防护**：仅绑定 `127.0.0.1` 回环地址、强制常量时间 Bearer Token 鉴权、拒绝浏览器 `Origin` 与非回环 `Host` 头（防 DNS 重绑定）、关闭分组后工具列表隐藏且拒绝调用、向 AI 返回抓包详情与 cURL 时默认脱敏 `Authorization` / `Cookie` / API Key 等敏感请求头（内部重放仍保留原头）。

## 隐私与本地数据目录

MortisBox 全部数据均保存在本地透明目录（`MortisBoxData/`）中，**无任何遥测上报、无账号登录或云同步**；仅在检查更新、于「偏好设置 → 可选扩展组件」中主动下载扩展，或主动开启「HTTP/HTTPS 抓包代理」时会访问网络（可选的「本地 MCP 服务」仅监听 `127.0.0.1` 回环地址）。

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

## 交流与反馈

如果你有功能建议、Bug 反馈或使用交流：
- 欢迎在 [GitHub Discussions](https://github.com/emperorduck88/MortisBox/discussions) 参与讨论，或提交 [Issue](https://github.com/emperorduck88/MortisBox/issues)。
- 如果 MortisBox 帮你省下了内存和硬盘空间，欢迎点个 **Star** 支持一下！

## 开源协议

本项目采用 [MIT License](./LICENSE) 开源。
关于运行时按需下载的第三方扩展组件及编译期开源依赖的协议说明，请参阅 [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md)。
