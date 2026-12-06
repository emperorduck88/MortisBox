use crate::models::{ExtensionStatus, MediaRecord, NoteItem, UpsertNotePayload};
use crate::state::{tr, AppState};
use crate::storage::measure_dir;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use uuid::Uuid;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hide_console(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("MortisBox/0.1 (Desktop Utility)")
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| e.to_string())
}

pub fn ffmpeg_dir(data_root: &Path) -> PathBuf {
    data_root.join("models").join("ffmpeg")
}

pub fn asr_dir(data_root: &Path) -> PathBuf {
    data_root.join("models").join("asr-sensevoice")
}

/// Find FFmpeg either in our portable `models/ffmpeg/` or on the user's system PATH.
pub fn find_ffmpeg_binary(data_root: &Path) -> Option<PathBuf> {
    let bin_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let local = ffmpeg_dir(data_root).join(bin_name);
    if local.exists() {
        return Some(local);
    }
    // Check nested bin/ directory from extracted archive
    let nested = ffmpeg_dir(data_root).join("bin").join(bin_name);
    if nested.exists() {
        return Some(nested);
    }
    // On macOS, Finder-launched GUI apps often omit Homebrew paths from PATH
    #[cfg(target_os = "macos")]
    {
        for brew_path in ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"] {
            let p = PathBuf::from(brew_path);
            if p.exists() {
                return Some(p);
            }
        }
    }
    // Fallback to system PATH (always hide console window on Windows)
    let mut probe = Command::new(bin_name);
    hide_console(&mut probe);
    if let Ok(output) = probe
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        if output.success() {
            return Some(PathBuf::from(bin_name));
        }
    }
    None
}

pub fn find_asr_cli_and_model(data_root: &Path) -> Option<(PathBuf, PathBuf, PathBuf)> {
    let base = asr_dir(data_root);
    let cli_name = if cfg!(windows) {
        "sherpa-onnx-offline.exe"
    } else {
        "sherpa-onnx-offline"
    };
    let cli = base.join(cli_name);
    let model = base.join("model.int8.onnx");
    let tokens = base.join("tokens.txt");
    if cli.exists() && model.exists() && tokens.exists() {
        Some((cli, model, tokens))
    } else {
        None
    }
}

pub fn list_extensions_for_root(root: &Path) -> Vec<ExtensionStatus> {
    let ff_path = find_ffmpeg_binary(root);
    let (ff_bytes, _) = measure_dir(&ffmpeg_dir(root));

    let asr_ready = find_asr_cli_and_model(root).is_some();
    let (asr_bytes, _) = measure_dir(&asr_dir(root));

    let ff_est_mb = if cfg!(windows) { 140 } else { 40 };

    vec![
        ExtensionStatus {
            id: "ffmpeg".into(),
            name: tr("FFmpeg 媒体处理组件", "FFmpeg Media Engine").into(),
            installed: ff_path.is_some(),
            path: ff_path
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            byte_size: ff_bytes,
            description: tr(
                "用于 Windows 录屏采集编码、录屏/录音裁剪、视频插入图片合成、分辨率帧率降级压缩、GIF 导出与音频转码（独立 GPL 外部可执行程序，macOS 原生秒存不依赖）",
                "Used for Windows screen capture/encoding, trimming, video image overlays, resolution/FPS downscaling, GIF export, and audio extraction (standalone GPL binary; macOS native fast save works without it)",
            )
            .into(),
            estimated_download_mb: ff_est_mb,
        },
        ExtensionStatus {
            id: "asr_sensevoice".into(),
            name: tr("SenseVoice-Small 离线语音转文字模型", "SenseVoice-Small Offline ASR Model").into(),
            installed: asr_ready,
            path: asr_dir(root).to_string_lossy().to_string(),
            byte_size: asr_bytes,
            description: tr(
                "sherpa-onnx（Apache-2.0）+ SenseVoice-Small int8 量化离线模型（FunASR 模型协议），中英混说带标点；独立短命进程运行，转写完成立刻释放 100% 内存",
                "sherpa-onnx (Apache-2.0) + SenseVoice-Small int8 offline speech-to-text (FunASR Model License); exits immediately after transcription to free 100% RAM",
            )
            .into(),
            estimated_download_mb: 230,
        },
    ]
}

#[tauri::command]
pub async fn list_extensions(state: tauri::State<'_, AppState>) -> Result<Vec<ExtensionStatus>, String> {
    let root = state.storage.read().data_root.clone();
    tokio::task::spawn_blocking(move || list_extensions_for_root(&root))
        .await
        .map_err(|e| format!("{}: {e}", tr("读取扩展状态失败", "Failed to read extension status")))
}

#[tauri::command]
pub async fn download_extension(
    state: tauri::State<'_, AppState>,
    extension_id: String,
) -> Result<ExtensionStatus, String> {
    let root = state.storage.read().data_root.clone();
    match extension_id.as_str() {
        "ffmpeg" => {
            download_ffmpeg_bundle(&root).await?;
        }
        "asr_sensevoice" => {
            download_sensevoice_bundle(&root).await?;
        }
        _ => return Err(tr("未知扩展组件", "Unknown extension").into()),
    }
    let root_c = root.clone();
    let id_c = extension_id.clone();
    tokio::task::spawn_blocking(move || list_extensions_for_root(&root_c))
        .await
        .map_err(|e| format!("{}: {e}", tr("刷新扩展状态失败", "Failed to refresh extension status")))?
        .into_iter()
        .find(|e| e.id == id_c)
        .ok_or_else(|| tr("扩展状态刷新失败", "Failed to refresh extension status").into())
}

/// Stream a remote archive directly to disk in `temp/` so 200MB+ downloads use < 1MB RAM.
async fn stream_url_to_file(client: &reqwest::Client, url: &str, dest: &Path) -> Result<(), String> {
    let mut resp = client
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("{}: {e}", tr("网络下载失败", "Download request failed")))?;

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = fs::File::create(dest).map_err(|e| e.to_string())?;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("{}: {e}", tr("下载中断", "Download interrupted")))?
    {
        file.write_all(&chunk).map_err(|e| e.to_string())?;
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(())
}

async fn download_ffmpeg_bundle(data_root: &Path) -> Result<(), String> {
    let target_dir = ffmpeg_dir(data_root);
    fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;

    let url = if cfg!(windows) {
        "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        // Native Apple Silicon (arm64) release build — avoids Rosetta 2 requirement
        "https://ffmpeg.martin-riedl.de/redirect/latest/macos/arm64/release/ffmpeg.zip"
    } else {
        "https://ffmpeg.martin-riedl.de/redirect/latest/macos/amd64/release/ffmpeg.zip"
    };

    let tmp_zip = data_root
        .join("temp")
        .join(format!("dl_ffmpeg_{}.zip", Uuid::new_v4()));
    let client = http_client()?;
    if let Err(e) = stream_url_to_file(&client, url, &tmp_zip).await {
        let _ = fs::remove_file(&tmp_zip);
        return Err(format!(
            "{}: {e}",
            tr(
                "下载 FFmpeg 失败（请检查网络或手动放入 models/ffmpeg/）",
                "Failed to download FFmpeg (check network or place binary into models/ffmpeg/)",
            )
        ));
    }

    let tmp_c = tmp_zip.clone();
    let target_c = target_dir.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let file = fs::File::open(&tmp_c).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| format!("{}: {e}", tr("解压 FFmpeg 失败", "Failed to extract FFmpeg")))?;
        let want_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            let name = entry.name().to_string();
            let is_match = name == want_name || name.ends_with(&format!("/{want_name}"));
            if is_match && !entry.is_dir() {
                let out_path = target_c.join(want_name);
                let mut out = fs::File::create(&out_path).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(0o755));
                }
                return Ok(());
            }
        }
        Err(tr(
            "压缩包中未找到 ffmpeg 可执行文件",
            "Could not find ffmpeg executable inside archive",
        )
        .into())
    })
    .await
    .map_err(|e| format!("{}: {e}", tr("解压线程异常", "Extraction task failed")))?;

    let _ = fs::remove_file(&tmp_zip);
    res
}

async fn download_sensevoice_bundle(data_root: &Path) -> Result<(), String> {
    let target_dir = asr_dir(data_root);
    fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;

    let client = http_client()?;
    let model_url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17.tar.bz2";
    let tmp_model = data_root
        .join("temp")
        .join(format!("dl_sensevoice_{}.tar.bz2", Uuid::new_v4()));

    if let Err(e) = stream_url_to_file(&client, model_url, &tmp_model).await {
        let _ = fs::remove_file(&tmp_model);
        return Err(format!(
            "{}: {e}",
            tr(
                "下载 SenseVoice 模型失败（可手动解压至 models/asr-sensevoice/）",
                "Failed to download SenseVoice model (or extract manually into models/asr-sensevoice/)",
            )
        ));
    }

    let tmp_model_c = tmp_model.clone();
    let target_c1 = target_dir.clone();
    let extract_model_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let file = fs::File::open(&tmp_model_c).map_err(|e| e.to_string())?;
        let decoder = bzip2::read::BzDecoder::new(std::io::BufReader::new(file));
        let mut archive = tar::Archive::new(decoder);
        for entry in archive.entries().map_err(|e| e.to_string())?.flatten() {
            let mut entry = entry;
            let path_str = entry
                .path()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            if path_str.ends_with("model.int8.onnx") {
                let mut out = fs::File::create(target_c1.join("model.int8.onnx"))
                    .map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            } else if path_str.ends_with("tokens.txt") {
                let mut out =
                    fs::File::create(target_c1.join("tokens.txt")).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("{}: {e}", tr("解压模型线程异常", "Model extraction task failed")))?;
    let _ = fs::remove_file(&tmp_model);
    extract_model_res?;

    let cli_url = if cfg!(windows) {
        "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.10.30/sherpa-onnx-v1.10.30-win-x64-shared.tar.bz2"
    } else if cfg!(target_arch = "aarch64") {
        "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.10.30/sherpa-onnx-v1.10.30-osx-arm64-shared.tar.bz2"
    } else {
        "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.10.30/sherpa-onnx-v1.10.30-osx-x64-shared.tar.bz2"
    };

    let tmp_cli = data_root
        .join("temp")
        .join(format!("dl_sherpa_cli_{}.tar.bz2", Uuid::new_v4()));
    if let Err(e) = stream_url_to_file(&client, cli_url, &tmp_cli).await {
        let _ = fs::remove_file(&tmp_cli);
        return Err(format!(
            "{}: {e}",
            tr("下载 sherpa-onnx 运行器失败", "Failed to download sherpa-onnx runner")
        ));
    }

    let tmp_cli_c = tmp_cli.clone();
    let target_c2 = target_dir.clone();
    let extract_cli_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let file = fs::File::open(&tmp_cli_c).map_err(|e| e.to_string())?;
        let cli_dec = bzip2::read::BzDecoder::new(std::io::BufReader::new(file));
        extract_sherpa_cli_tar(cli_dec, &target_c2)
    })
    .await
    .map_err(|e| format!("{}: {e}", tr("解压运行器线程异常", "Runner extraction task failed")))?;
    let _ = fs::remove_file(&tmp_cli);
    extract_cli_res
}

fn extract_sherpa_cli_tar<R: std::io::Read>(reader: R, target_dir: &Path) -> Result<(), String> {
    let mut cli_tar = tar::Archive::new(reader);
    let mut deferred_links: Vec<(String, String)> = Vec::new();

    for entry in cli_tar.entries().map_err(|e| e.to_string())?.flatten() {
        let mut entry = entry;
        let p = entry.path().map(|x| x.to_path_buf()).unwrap_or_default();
        let Some(fname) = p.file_name().map(|s| s.to_string_lossy().to_string()) else {
            continue;
        };
        let keep = fname == "sherpa-onnx-offline"
            || fname == "sherpa-onnx-offline.exe"
            || fname.ends_with(".dll")
            || fname.ends_with(".dylib");
        if !keep {
            continue;
        }

        let entry_type = entry.header().entry_type();
        if entry_type.is_file() {
            let dst = target_dir.join(&fname);
            let mut out = fs::File::create(&dst).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if fname == "sherpa-onnx-offline" {
                    let _ = fs::set_permissions(&dst, fs::Permissions::from_mode(0o755));
                }
            }
        } else if entry_type.is_symlink() || entry_type.is_hard_link() {
            if let Ok(Some(link_target)) = entry.link_name() {
                if let Some(target_fname) = link_target
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                {
                    deferred_links.push((fname, target_fname));
                }
            }
        }
    }

    // Materialize macOS .dylib symlinks after regular files are extracted so dyld never sees 0-byte stubs
    let link_map: std::collections::HashMap<String, String> =
        deferred_links.iter().cloned().collect();
    for (link_name, mut target_name) in deferred_links {
        // Resolve chained symlinks (e.g. libfoo.dylib -> libfoo.1.dylib -> libfoo.1.2.dylib)
        let mut hops = 0usize;
        while let Some(next) = link_map.get(&target_name) {
            if hops >= 8 || next == &target_name {
                break;
            }
            target_name = next.clone();
            hops += 1;
        }
        let target_path = target_dir.join(&target_name);
        if !target_path.is_file() {
            continue;
        }
        let dst = target_dir.join(&link_name);
        if dst.exists() || dst.symlink_metadata().is_ok() {
            let _ = fs::remove_file(&dst);
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&target_name, &dst).map_err(|e| e.to_string())?;
        }
        #[cfg(not(unix))]
        {
            fs::copy(&target_path, &dst).map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

#[tauri::command]
pub async fn uninstall_extension(
    state: tauri::State<'_, AppState>,
    extension_id: String,
) -> Result<(), String> {
    let root = state.storage.read().data_root.clone();
    let dir = match extension_id.as_str() {
        "ffmpeg" => ffmpeg_dir(&root),
        "asr_sensevoice" => asr_dir(&root),
        _ => return Err(tr("未知扩展组件", "Unknown extension").into()),
    };
    tokio::task::spawn_blocking(move || {
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("{}: {e}", tr("卸载线程异常", "Uninstall task failed")))?
}

/// Run offline ASR in an isolated short-lived subprocess on a blocking thread so neither UI nor Tokio workers ever stall.
#[tauri::command]
pub async fn transcribe_media_record(
    state: tauri::State<'_, AppState>,
    media_id: String,
) -> Result<MediaRecord, String> {
    let db = state.db();
    let rec = db
        .get_media_record(&media_id)?
        .ok_or_else(|| tr("找不到该媒体文件", "Media record not found").to_string())?;

    let root = state.storage.read().data_root.clone();
    let (cli, model, tokens) = find_asr_cli_and_model(&root).ok_or_else(|| {
        tr(
            "尚未下载离线语音转文字模型，请先前往「设置 → 可选扩展组件」按需下载 SenseVoice 模型",
            "Offline speech-to-text model is not installed. Please download SenseVoice in Settings → Optional Extensions",
        )
        .to_string()
    })?;
    let src_abs = state.storage.read().resolve_media_path(&rec.rel_path)?;

    let transcript = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let temp_wav = root
            .join("temp")
            .join(format!("asr_in_{}.wav", Uuid::new_v4()));

        let src_ext = src_abs
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        let input_for_asr = if src_ext == "wav" {
            if let Some(ffmpeg) = find_ffmpeg_binary(&root) {
                let mut ff = Command::new(ffmpeg);
                hide_console(&mut ff);
                let status = ff
                    .args(["-y", "-i"])
                    .arg(&src_abs)
                    .args(["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"])
                    .arg(&temp_wav)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                if status.map(|s| s.success()).unwrap_or(false) && temp_wav.exists() {
                    temp_wav.clone()
                } else {
                    src_abs.clone()
                }
            } else {
                src_abs.clone()
            }
        } else {
            let ffmpeg = find_ffmpeg_binary(&root).ok_or_else(|| {
                tr(
                    "转写非 WAV 格式（MP4/M4A/MP3）需要先下载 FFmpeg 扩展提取 16kHz 音频轨",
                    "Transcribing non-WAV formats (MP4/M4A/MP3) requires the FFmpeg extension to extract a 16kHz audio track",
                )
                .to_string()
            })?;
            let mut ff = Command::new(ffmpeg);
            hide_console(&mut ff);
            let status = ff
                .args(["-y", "-i"])
                .arg(&src_abs)
                .args(["-vn", "-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"])
                .arg(&temp_wav)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|e| format!("{}: {e}", tr("提取音轨失败", "Failed to extract audio track")))?;
            if !status.success() {
                return Err(tr(
                    "无法从该文件提取有效音轨",
                    "Could not extract a valid audio track from this file",
                )
                .into());
            }
            temp_wav.clone()
        };

        let cli_dir = cli.parent().unwrap_or(Path::new(".")).to_path_buf();
        let mut asr_cmd = Command::new(&cli);
        hide_console(&mut asr_cmd);
        asr_cmd.current_dir(&cli_dir);
        #[cfg(target_os = "macos")]
        {
            asr_cmd.env("DYLD_LIBRARY_PATH", &cli_dir);
        }
        let output = asr_cmd
            .arg(format!("--sense-voice-model={}", model.display()))
            .arg("--sense-voice-use-itn=true")
            .arg(format!("--tokens={}", tokens.display()))
            .arg("--num-threads=4")
            .arg(&input_for_asr)
            .output()
            .map_err(|e| {
                format!(
                    "{}: {e}",
                    tr("启动离线转写进程失败", "Failed to start offline transcription process")
                )
            })?;

        if temp_wav.exists() {
            let _ = fs::remove_file(&temp_wav);
        }

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!("{}: {err}", tr("离线转写失败", "Offline transcription failed")));
        }

        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let text = parse_sherpa_transcript(&combined);
        let sidecar_txt = src_abs.with_extension("txt");
        let _ = fs::write(&sidecar_txt, &text);
        Ok(text)
    })
    .await
    .map_err(|e| format!("{}: {e}", tr("语音转写线程异常", "Transcription task failed")))??;

    db.update_media_transcript(&media_id, &transcript)
}

fn parse_sherpa_transcript(raw: &str) -> String {
    for line in raw.lines().rev() {
        let trimmed = line.trim();
        if trimmed.starts_with('{') && trimmed.contains("\"text\"") {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
                if let Some(txt) = val.get("text").and_then(|t| t.as_str()) {
                    return txt.trim().to_string();
                }
            }
        }
    }
    raw.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty() && !l.starts_with("Elapsed") && !l.starts_with("Real time"))
        .unwrap_or("")
        .to_string()
}

#[tauri::command]
pub fn transcript_to_note(
    state: tauri::State<'_, AppState>,
    media_id: String,
) -> Result<NoteItem, String> {
    let rec = state
        .db()
        .get_media_record(&media_id)?
        .ok_or_else(|| tr("找不到该媒体记录", "Media record not found").to_string())?;
    if rec.transcript_text.trim().is_empty() {
        return Err(tr("该媒体尚未生成转写文字", "No transcript generated for this media yet").into());
    }
    state.db().upsert_note(&UpsertNotePayload {
        id: None,
        title: format!("{} · {}", tr("语音转文字", "Transcript"), rec.title),
        content: rec.transcript_text,
        tags: vec![tr("语音转文字", "Transcript").into()],
        is_pinned: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_dylib_symlink_without_creating_zero_byte_stub() {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);

            // Symlink entry appearing BEFORE its target regular file
            let mut sym_hdr = tar::Header::new_gnu();
            sym_hdr.set_entry_type(tar::EntryType::Symlink);
            sym_hdr.set_size(0);
            sym_hdr.set_mode(0o777);
            builder
                .append_link(
                    &mut sym_hdr,
                    "pkg/lib/libonnxruntime.dylib",
                    "libonnxruntime.1.17.1.dylib",
                )
                .unwrap();

            let payload = b"fake-mach-o-dylib-bytes";
            let mut file_hdr = tar::Header::new_gnu();
            file_hdr.set_entry_type(tar::EntryType::Regular);
            file_hdr.set_size(payload.len() as u64);
            file_hdr.set_mode(0o755);
            file_hdr.set_cksum();
            builder
                .append_data(
                    &mut file_hdr,
                    "pkg/lib/libonnxruntime.1.17.1.dylib",
                    &payload[..],
                )
                .unwrap();
            builder.finish().unwrap();
        }

        let tmp_dir = std::env::temp_dir().join(format!("mortisbox_asr_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&tmp_dir).unwrap();
        extract_sherpa_cli_tar(&tar_bytes[..], &tmp_dir).unwrap();

        let alias_bytes = fs::read(tmp_dir.join("libonnxruntime.dylib")).unwrap();
        assert_eq!(alias_bytes, b"fake-mach-o-dylib-bytes");
        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
