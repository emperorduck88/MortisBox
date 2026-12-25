import { t } from "@/i18n";

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let idx = 0;
  let value = bytes;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx++;
  }
  return `${value >= 100 || idx === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[idx]}`;
}

export function formatDuration(msOrSec: number, isSeconds = false): string {
  const totalSec = Math.max(0, isSeconds ? msOrSec : msOrSec / 1000);
  const roundedTenths = Math.round(totalSec * 10);
  const mins = Math.floor(roundedTenths / 600);
  const secs = Math.floor((roundedTenths % 600) / 10);
  const tenths = roundedTenths % 10;
  const mm = String(mins).padStart(2, "0");
  const ss = String(secs).padStart(2, "0");
  return isSeconds ? `${mm}:${ss}.${tenths}` : `${mm}:${ss}`;
}

export function formatRelativeTime(unixMs: number): string {
  const diff = Date.now() - unixMs;
  if (diff < 60_000) return t("common.justNow");
  if (diff < 3_600_000) return t("common.minutesAgo", { n: Math.floor(diff / 60_000) });
  if (diff < 86_400_000) return t("common.hoursAgo", { n: Math.floor(diff / 3_600_000) });
  const d = new Date(unixMs);
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${m}-${day} ${hh}:${mm}`;
}

export function formatDateTime(unixMs: number): string {
  const d = new Date(unixMs);
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${y}-${m}-${day} ${hh}:${mm}`;
}

/**
 * Estimate exported video/GIF/audio byte size based on trimmed duration,
 * target resolution, fps, and quality preset.
 */
export function estimateExportSizeBytes(params: {
  mode: "screen" | "audio";
  format: "mp4" | "gif" | "m4a" | "mp3" | "wav";
  durationSec: number;
  width: number;
  height: number;
  fps: number;
  quality: "high" | "medium" | "compact";
  hasAudio: boolean;
}): number {
  const dur = Math.max(0.1, params.durationSec);
  if (params.mode === "audio") {
    if (params.format === "wav") {
      // 48kHz * 2ch * 16bit = ~192 KB/s
      return Math.round(dur * 192_000);
    }
    const kbps =
      params.quality === "high" ? 192 : params.quality === "medium" ? 128 : 96;
    return Math.round((dur * kbps * 1000) / 8);
  }

  const pixels = Math.max(1, params.width * params.height);
  const fps = Math.max(1, params.fps);

  if (params.format === "gif") {
    // Empirical bytes-per-pixel-frame for screen content GIFs
    const factor =
      params.quality === "high"
        ? 0.14
        : params.quality === "medium"
        ? 0.09
        : 0.055;
    return Math.round(pixels * fps * dur * factor);
  }

  // H.264 MP4 empirical bitrate scaled by resolution & fps
  const basePixels1080p = 1920 * 1080;
  const resRatio = Math.pow(pixels / basePixels1080p, 0.85);
  const fpsRatio = Math.pow(fps / 30, 0.65);
  const base1080p30Bps =
    params.quality === "high"
      ? 6_500_000
      : params.quality === "medium"
      ? 3_600_000
      : 1_800_000;
  const videoBps = Math.max(350_000, base1080p30Bps * resRatio * fpsRatio);
  const audioBps = params.hasAudio ? 128_000 : 0;
  return Math.round(((videoBps + audioBps) * dur) / 8);
}

export const RESOLUTION_PRESETS: Array<{
  key: "native" | "4k" | "2k" | "1080p" | "720p" | "480p" | "360p";
  label: string;
  height: number;
}> = [
  { key: "native", label: "原生分辨率", height: 99999 },
  { key: "4k", label: "4K (2160p)", height: 2160 },
  { key: "2k", label: "2K (1440p)", height: 1440 },
  { key: "1080p", label: "1080p", height: 1080 },
  { key: "720p", label: "720p", height: 720 },
  { key: "480p", label: "480p", height: 480 },
  { key: "360p", label: "360p", height: 360 },
];

export const FPS_PRESETS = [240, 165, 144, 120, 60, 30, 24, 15, 10];
