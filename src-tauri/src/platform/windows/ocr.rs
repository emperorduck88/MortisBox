use crate::models::OcrResult;
use windows::Graphics::Imaging::{BitmapDecoder, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

pub fn is_winrt_ocr_available() -> bool {
    OcrEngine::TryCreateFromUserProfileLanguages().is_ok()
}

pub fn available_ocr_languages() -> Vec<String> {
    let Ok(langs) = OcrEngine::AvailableRecognizerLanguages() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for lang in langs {
        if let Ok(tag) = lang.LanguageTag() {
            out.push(tag.to_string());
        }
    }
    out
}

/// Zero-footprint offline OCR using Windows 10/11 built-in WinRT `Windows.Media.Ocr.OcrEngine`.
/// Runs inside a dedicated COM MTA thread so WinRT `.get()` NEVER deadlocks the UI STA thread.
pub fn run_winrt_ocr(png_bytes: &[u8]) -> Result<OcrResult, String> {
    let data = png_bytes.to_vec();
    let handle = std::thread::Builder::new()
        .name("mortisbox-winrt-ocr".into())
        .spawn(move || unsafe {
            let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let res = run_winrt_ocr_mta(&data);
            if com_ok {
                CoUninitialize();
            }
            res
        })
        .map_err(|e| format!("{}: {e}", crate::state::tr("启动 OCR 线程失败", "Failed to start OCR thread")))?;

    handle
        .join()
        .map_err(|_| crate::state::tr("OCR 线程异常终止", "OCR thread terminated unexpectedly").to_string())?
}

fn run_winrt_ocr_mta(png_bytes: &[u8]) -> Result<OcrResult, String> {
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| {
        format!(
            "{}: {e}",
            crate::state::tr(
                "无法初始化 Windows 系统 OCR 引擎（请确认已在 Windows 语言设置中安装中文或英文语言包）",
                "Failed to initialize Windows OCR engine (ensure an English or Chinese language pack is installed in Windows Language Settings)",
            )
        )
    })?;

    let stream = InMemoryRandomAccessStream::new().map_err(|e| e.to_string())?;
    let writer = DataWriter::CreateDataWriter(&stream).map_err(|e| e.to_string())?;
    writer.WriteBytes(png_bytes).map_err(|e| e.to_string())?;
    writer
        .StoreAsync()
        .map_err(|e| e.to_string())?
        .get()
        .map_err(|e| e.to_string())?;
    writer
        .FlushAsync()
        .map_err(|e| e.to_string())?
        .get()
        .map_err(|e| e.to_string())?;
    let _ = writer.DetachStream();
    stream.Seek(0).map_err(|e| e.to_string())?;

    let decoder = BitmapDecoder::CreateAsync(&stream)
        .map_err(|e| e.to_string())?
        .get()
        .map_err(|e| format!("{}: {e}", crate::state::tr("解码截图失败", "Failed to decode screenshot")))?;

    let raw_bitmap = decoder
        .GetSoftwareBitmapAsync()
        .map_err(|e| e.to_string())?
        .get()
        .map_err(|e| format!("{}: {e}", crate::state::tr("读取位图失败", "Failed to read bitmap")))?;

    // Normalize pixel format to Bgra8 for maximum WinRT OcrEngine compatibility
    let bitmap = if raw_bitmap.BitmapPixelFormat().ok() != Some(BitmapPixelFormat::Bgra8) {
        SoftwareBitmap::Convert(&raw_bitmap, BitmapPixelFormat::Bgra8).unwrap_or(raw_bitmap)
    } else {
        raw_bitmap
    };

    let result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| e.to_string())?
        .get()
        .map_err(|e| format!("{}: {e}", crate::state::tr("Windows 原生 OCR 识别失败", "Windows native OCR failed")))?;

    let lines = result.Lines().map_err(|e| e.to_string())?;
    let mut collected = Vec::new();
    for i in 0..lines.Size().unwrap_or(0) {
        if let Ok(line) = lines.GetAt(i) {
            if let Ok(text) = line.Text() {
                collected.push(text.to_string());
            }
        }
    }

    let text = if collected.is_empty() {
        result.Text().map(|s| s.to_string()).unwrap_or_default()
    } else {
        collected.join("\n")
    };

    let lang_hint = engine
        .RecognizerLanguage()
        .ok()
        .and_then(|l| l.LanguageTag().ok())
        .map(|s| s.to_string());

    Ok(OcrResult {
        text,
        engine: "Windows Native OCR (WinRT)".into(),
        language_hint: lang_hint,
    })
}
