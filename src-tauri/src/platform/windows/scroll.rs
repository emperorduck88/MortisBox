use crate::platform::ScrollReverserHandle;

/// Mouse scroll reversal is intentionally disabled on Windows because `WH_MOUSE_LL`
/// combined with `SendInput` conflicts with Windows UIPI and can cause input lockups.
///
/// Scroll reversal remains supported on macOS via `CGEventTap`.
pub fn start_scroll_reverser(
    _reverse_horizontal: bool,
    _mouse_only: bool,
) -> Result<Box<dyn ScrollReverserHandle>, String> {
    Err(crate::state::tr(
        "Windows 暂不支持鼠标滚轮反转（该功能仅在 macOS 上可用）",
        "Mouse scroll reversal is only supported on macOS",
    )
    .into())
}
