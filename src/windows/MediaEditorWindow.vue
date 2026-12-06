<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { api, safeListen, toMediaUrl } from "@/api/tauri";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import {
  estimateExportSizeBytes,
  formatBytes,
  formatDuration,
  FPS_PRESETS,
  RESOLUTION_PRESETS,
} from "@/utils/format";
import type {
  AudioTrackClip,
  ExportProgressEvent,
  RecordingDraft,
  VideoImageOverlay,
  VideoTrackClip,
} from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import TrimTimeline from "@/components/ui/TrimTimeline.vue";

const props = defineProps<{ sessionId: string }>();
const toast = useToastStore();
const { t } = useI18n();

const draft = ref<RecordingDraft | null>(null);
const videoRef = ref<HTMLVideoElement | null>(null);
const audioRef = ref<HTMLAudioElement | null>(null);
const stageRef = ref<HTMLDivElement | null>(null);

const isPlaying = ref(false);
const mediaError = ref("");
const mediaReloadKey = ref(0);
const durationSec = ref(0);
const currentTimeSec = ref(0);
const trimStartSec = ref(0);
const trimEndSec = ref(0);

// Main track audio state
const mainAudioDetached = ref(false);
const mainAudioMuted = ref(false);
const mainAudioVolume = ref(1);

// Multi-track layers: Image overlays + Video tracks + Audio tracks
const overlays = ref<VideoImageOverlay[]>([]);
const selectedOverlayId = ref<string | null>(null);
const stagedOverlayPaths = new Set<string>();

const videoTracks = ref<VideoTrackClip[]>([]);
const selectedVideoTrackId = ref<string | null>(null);

const audioTracks = ref<AudioTrackClip[]>([]);
const selectedAudioTrackId = ref<string | null>(null);

// Zero-copy external file tokens to release when closing editor
const externalMediaTokens = new Set<string>();

// Sub-track media DOM elements for real-time synchronized playback
const videoTrackEls = new Map<string, HTMLVideoElement>();
const audioTrackEls = new Map<string, HTMLAudioElement>();
let syncRafId: number | null = null;

function setVideoTrackEl(id: string, el: unknown) {
  if (el instanceof HTMLVideoElement) {
    videoTrackEls.set(id, el);
  } else {
    videoTrackEls.delete(id);
  }
}

function setAudioTrackEl(id: string, el: unknown) {
  if (el instanceof HTMLAudioElement) {
    audioTrackEls.set(id, el);
  } else {
    audioTrackEls.delete(id);
  }
}

// Export parameters
const title = ref("");
const format = ref<"mp4" | "gif" | "m4a" | "mp3" | "wav">("mp4");
const resolutionKey = ref<"native" | "4k" | "2k" | "1080p" | "720p" | "480p" | "360p">("native");
const targetFps = ref<number>(60);
const quality = ref<"high" | "medium" | "compact">("high");

const exporting = ref(false);
const exportProgress = ref(0);
const exportStage = ref("");
const exportedCount = ref(0);
const isMaximized = ref(false);
let unlistenProgress: (() => void) | null = null;
let unlistenResize: (() => void) | null = null;

async function minimizeEditor() {
  await getCurrentWindow().minimize();
}

async function toggleMaximizeEditor() {
  const win = getCurrentWindow();
  await win.toggleMaximize();
  isMaximized.value = await win.isMaximized();
}

const isVideo = computed(() => draft.value?.mode === "screen");

const visibleOverlaysNow = computed(() =>
  overlays.value.filter(
    (ov) => currentTimeSec.value >= ov.startSec && currentTimeSec.value <= ov.endSec
  )
);

const availableResolutions = computed(() => {
  const nativeH = draft.value?.height || 1080;
  return RESOLUTION_PRESETS.filter((r) => r.key === "native" || r.height <= nativeH).map((r) =>
    r.key === "native" ? { ...r, label: t("res.native") } : r
  );
});

const availableFps = computed(() => {
  const nativeFps = draft.value?.fps || 60;
  const list = FPS_PRESETS.filter((f) => f <= nativeFps);
  if (!list.includes(nativeFps)) list.unshift(nativeFps);
  return list;
});

const resolvedTargetDims = computed(() => {
  const nw = draft.value?.width || 1920;
  const nh = draft.value?.height || 1080;
  if (resolutionKey.value === "native") return { width: nw, height: nh };
  const preset = RESOLUTION_PRESETS.find((r) => r.key === resolutionKey.value);
  if (!preset || preset.height >= nh) return { width: nw, height: nh };
  const scale = preset.height / nh;
  const evenW = Math.max(2, Math.round((nw * scale) / 2) * 2);
  const evenH = Math.max(2, Math.round(preset.height / 2) * 2);
  return { width: evenW, height: evenH };
});

const isTrimmed = computed(
  () =>
    trimStartSec.value > 0.05 ||
    (durationSec.value > 0 && trimEndSec.value < durationSec.value - 0.05)
);

const hasMultiTrackOrAudioEdits = computed(
  () =>
    videoTracks.value.length > 0 ||
    audioTracks.value.length > 0 ||
    mainAudioDetached.value ||
    mainAudioMuted.value ||
    Math.abs(mainAudioVolume.value - 1) > 0.01
);

const canFastNativeSave = computed(() => {
  if (!draft.value) return false;
  if (isTrimmed.value) return false;
  if (hasMultiTrackOrAudioEdits.value) return false;
  if (isVideo.value) {
    return (
      format.value === "mp4" &&
      resolutionKey.value === "native" &&
      targetFps.value === (draft.value.fps || 60) &&
      overlays.value.length === 0
    );
  }
  return draft.value.tempRelPath.toLowerCase().endsWith(`.${format.value}`);
});

const trimmedDurationSec = computed(() =>
  Math.max(0.1, trimEndSec.value - trimStartSec.value)
);

const estimatedSizeBytes = computed(() => {
  if (!draft.value) return 0;
  if (canFastNativeSave.value) return draft.value.byteSize;
  return estimateExportSizeBytes({
    mode: draft.value.mode,
    format: format.value,
    durationSec: trimmedDurationSec.value,
    width: resolvedTargetDims.value.width,
    height: resolvedTargetDims.value.height,
    fps: targetFps.value,
    quality: quality.value,
    hasAudio:
      (!mainAudioMuted.value && !mainAudioDetached.value && draft.value.hasAudio) ||
      audioTracks.value.some((a) => !a.muted) ||
      videoTracks.value.some((v) => v.hasAudio && !v.muted && !v.audioDetached),
  });
});

const gifTooHeavyWarning = computed(
  () =>
    isVideo.value &&
    format.value === "gif" &&
    (resolvedTargetDims.value.height > 1080 || targetFps.value > 20)
);

function getMediaEl(): HTMLMediaElement | null {
  return isVideo.value ? videoRef.value : audioRef.value;
}

function applyMainAudioProps() {
  const el = getMediaEl();
  if (!el) return;
  el.muted = mainAudioMuted.value || mainAudioDetached.value;
  el.volume = Math.min(1, Math.max(0, mainAudioVolume.value));
}

watch([mainAudioMuted, mainAudioDetached, mainAudioVolume], () => {
  applyMainAudioProps();
});

function syncSubTracks(tSec: number, playing: boolean) {
  // Sync additional video tracks (only play clips active at current playhead)
  for (const vt of videoTracks.value) {
    const el = videoTrackEls.get(vt.id);
    if (!el) continue;
    const active = tSec >= vt.startSec && tSec < vt.endSec;
    el.muted = vt.muted || vt.audioDetached;
    el.volume = Math.min(1, Math.max(0, vt.volume));
    if (active) {
      const targetTime = Math.max(
        0,
        Math.min(Math.max(0, vt.sourceDurationSec - 0.05), vt.trimInSec + (tSec - vt.startSec))
      );
      if (Math.abs(el.currentTime - targetTime) > (playing ? 0.25 : 0.05)) {
        try {
          el.currentTime = targetTime;
        } catch {
          // ignore before metadata loaded
        }
      }
      if (playing && el.paused) {
        void el.play().catch(() => {});
      } else if (!playing && !el.paused) {
        el.pause();
      }
    } else if (!el.paused) {
      el.pause();
    }
  }

  // Sync audio tracks (including detached video audio)
  for (const at of audioTracks.value) {
    const el = audioTrackEls.get(at.id);
    if (!el) continue;
    const active = tSec >= at.startSec && tSec < at.endSec;
    el.muted = at.muted;
    el.volume = Math.min(1, Math.max(0, at.volume));
    if (active) {
      const targetTime = Math.max(
        0,
        Math.min(Math.max(0, at.sourceDurationSec - 0.05), at.trimInSec + (tSec - at.startSec))
      );
      if (Math.abs(el.currentTime - targetTime) > (playing ? 0.25 : 0.05)) {
        try {
          el.currentTime = targetTime;
        } catch {
          // ignore before metadata loaded
        }
      }
      if (playing && el.paused) {
        void el.play().catch(() => {});
      } else if (!playing && !el.paused) {
        el.pause();
      }
    } else if (!el.paused) {
      el.pause();
    }
  }
}

function pauseAllSubTracks() {
  for (const el of videoTrackEls.values()) {
    if (!el.paused) el.pause();
  }
  for (const el of audioTrackEls.values()) {
    if (!el.paused) el.pause();
  }
}

function startSyncLoop() {
  if (syncRafId !== null) return;
  const tick = () => {
    const el = getMediaEl();
    if (!el || el.paused) {
      syncRafId = null;
      return;
    }
    const cur = Number(el.currentTime.toFixed(2));
    currentTimeSec.value = cur;
    if (cur >= trimEndSec.value) {
      el.pause();
      el.currentTime = trimStartSec.value;
      currentTimeSec.value = trimStartSec.value;
      isPlaying.value = false;
      pauseAllSubTracks();
      syncRafId = null;
      return;
    }
    syncSubTracks(cur, true);
    syncRafId = window.requestAnimationFrame(tick);
  };
  syncRafId = window.requestAnimationFrame(tick);
}

function stopSyncLoop() {
  if (syncRafId !== null) {
    window.cancelAnimationFrame(syncRafId);
    syncRafId = null;
  }
}

function onLoadedMetadata() {
  mediaError.value = "";
  const el = getMediaEl();
  if (!el) return;
  applyMainAudioProps();
  const dur =
    Number.isFinite(el.duration) && el.duration > 0
      ? el.duration
      : (draft.value?.durationMs || 1000) / 1000;
  durationSec.value = Number(dur.toFixed(2));
  trimStartSec.value = 0;
  trimEndSec.value = durationSec.value;
  if (isVideo.value && videoRef.value && draft.value) {
    if (videoRef.value.videoWidth > 0 && videoRef.value.videoHeight > 0) {
      draft.value.width = videoRef.value.videoWidth;
      draft.value.height = videoRef.value.videoHeight;
    }
  }
}

function onMediaError() {
  const el = getMediaEl();
  const code = el?.error?.code;
  const desc =
    code === 1
      ? t("editor.errAborted")
      : code === 2
      ? t("editor.errNetwork")
      : code === 3
      ? t("editor.errDecode")
      : code === 4
      ? t("editor.errUnsupported")
      : t("editor.errGeneric");
  mediaError.value = desc;
  isPlaying.value = false;
  pauseAllSubTracks();
  toast.error(desc);
}

function reloadMediaPreview() {
  mediaError.value = "";
  isPlaying.value = false;
  pauseAllSubTracks();
  mediaReloadKey.value++;
}

function onTimeUpdate() {
  const el = getMediaEl();
  if (!el) return;
  currentTimeSec.value = Number(el.currentTime.toFixed(2));
  if (isPlaying.value && currentTimeSec.value >= trimEndSec.value) {
    el.pause();
    el.currentTime = trimStartSec.value;
    isPlaying.value = false;
    pauseAllSubTracks();
    stopSyncLoop();
  }
}

async function togglePlay() {
  const el = getMediaEl();
  if (!el) return;
  if (el.paused) {
    applyMainAudioProps();
    if (el.currentTime < trimStartSec.value || el.currentTime >= trimEndSec.value) {
      el.currentTime = trimStartSec.value;
      currentTimeSec.value = trimStartSec.value;
    }
    try {
      await el.play();
      mediaError.value = "";
      isPlaying.value = true;
      syncSubTracks(el.currentTime, true);
      startSyncLoop();
    } catch (err) {
      isPlaying.value = false;
      pauseAllSubTracks();
      const msg = t("editor.playFailed", { err: String(err) });
      mediaError.value = msg;
      toast.error(msg);
    }
  } else {
    el.pause();
    isPlaying.value = false;
    pauseAllSubTracks();
    stopSyncLoop();
  }
}

function seekTo(sec: number) {
  const el = getMediaEl();
  if (el) el.currentTime = sec;
  currentTimeSec.value = sec;
  syncSubTracks(sec, isPlaying.value);
}

function onFormatChange() {
  if (format.value === "gif") {
    if (resolvedTargetDims.value.height > 720) resolutionKey.value = "720p";
    if (targetFps.value > 15) targetFps.value = 15;
  }
}

// ==================== Add Image / Video / Audio Tracks ====================

async function addImageOverlay() {
  try {
    const picked = await openFileDialog({
      multiple: false,
      filters: [{ name: t("editor.insertImage"), extensions: ["png", "jpg", "jpeg", "webp", "bmp"] }],
    });
    if (!picked || Array.isArray(picked)) return;
    const staged = await api.stageOverlayImage(picked);
    stagedOverlayPaths.add(staged.relPath);

    const videoW = Math.max(2, draft.value?.width || 1920);
    const videoH = Math.max(2, draft.value?.height || 1080);
    const imgW = Math.max(1, staged.width || 300);
    const imgH = Math.max(1, staged.height || 200);
    const imgAspect = imgW / imgH;

    let wRatio = 0.28;
    let hRatio = (wRatio * videoW) / imgAspect / videoH;
    if (hRatio > 0.45) {
      hRatio = 0.45;
      wRatio = (hRatio * videoH * imgAspect) / videoW;
    }
    wRatio = Math.min(0.85, Math.max(0.06, wRatio));
    hRatio = Math.min(0.85, Math.max(0.06, hRatio));

    const maxDur = trimEndSec.value || durationSec.value || 1;
    const start = Math.min(maxDur - 0.2, Math.max(trimStartSec.value, currentTimeSec.value));
    const safeStart = Math.max(0, start);
    const end = Math.min(maxDur, safeStart + 3);
    const id = `ov_${Date.now()}`;
    overlays.value.push({
      id,
      imagePath: staged.relPath,
      previewUrl: toMediaUrl(staged.relPath),
      xRatio: Math.max(0, (1 - wRatio) / 2),
      yRatio: Math.max(0, (1 - hRatio) / 2),
      wRatio,
      hRatio,
      startSec: Number(safeStart.toFixed(2)),
      endSec: Number(Math.max(safeStart + 0.2, end).toFixed(2)),
      opacity: 1,
    });
    selectedOverlayId.value = id;
    toast.success(t("editor.imageInserted"));
  } catch (err) {
    toast.error(t("editor.imageInsertFailed", { err: String(err) }));
  }
}

async function addVideoTrack() {
  try {
    const picked = await openFileDialog({
      multiple: false,
      filters: [
        {
          name: t("editor.addVideoTrack"),
          extensions: ["mp4", "mov", "webm", "mkv", "avi", "m4v"],
        },
      ],
    });
    if (!picked || Array.isArray(picked)) return;
    const probed = await api.stageEditorTrackMedia(picked);
    if (probed.relPath.startsWith("ext/")) {
      externalMediaTokens.add(probed.relPath);
    }

    const baseW = Math.max(2, draft.value?.width || 1920);
    const baseH = Math.max(2, draft.value?.height || 1080);
    const clipW = Math.max(2, probed.width || 640);
    const clipH = Math.max(2, probed.height || 360);
    const aspect = clipW / clipH;

    let wRatio = 0.34;
    let hRatio = (wRatio * baseW) / aspect / baseH;
    if (hRatio > 0.48) {
      hRatio = 0.48;
      wRatio = (hRatio * baseH * aspect) / baseW;
    }
    wRatio = Math.min(0.95, Math.max(0.08, wRatio));
    hRatio = Math.min(0.95, Math.max(0.08, hRatio));

    const maxDur = trimEndSec.value || durationSec.value || 1;
    const srcDur = probed.durationMs > 0 ? probed.durationMs / 1000 : Math.max(1, maxDur);
    const start = Math.max(0, Math.min(maxDur - 0.2, Math.max(trimStartSec.value, currentTimeSec.value)));
    const end = Math.min(maxDur, start + srcDur);
    const id = `vt_${Date.now()}`;

    videoTracks.value.push({
      id,
      sourcePath: probed.relPath,
      title: probed.title,
      sourceDurationSec: Number(srcDur.toFixed(2)),
      trimInSec: 0,
      startSec: Number(start.toFixed(2)),
      endSec: Number(Math.max(start + 0.2, end).toFixed(2)),
      xRatio: Math.max(0, 1 - wRatio - 0.04),
      yRatio: Math.max(0, 1 - hRatio - 0.04),
      wRatio,
      hRatio,
      opacity: 1,
      volume: 1,
      muted: false,
      hasAudio: probed.hasAudio,
      audioDetached: false,
    });
    selectedVideoTrackId.value = id;
    toast.success(t("editor.videoAdded"));
  } catch (err) {
    toast.error(t("editor.trackAddFailed", { err: String(err) }));
  }
}

async function addAudioTrack() {
  try {
    const picked = await openFileDialog({
      multiple: false,
      filters: [
        {
          name: t("editor.addAudioTrack"),
          extensions: ["mp3", "m4a", "wav", "ogg", "flac", "aac", "mp4", "mov", "webm"],
        },
      ],
    });
    if (!picked || Array.isArray(picked)) return;
    const probed = await api.stageEditorTrackMedia(picked);
    if (probed.relPath.startsWith("ext/")) {
      externalMediaTokens.add(probed.relPath);
    }
    if (!probed.hasAudio) {
      toast.warning(t("editor.noAudioStream"));
      return;
    }

    const maxDur = trimEndSec.value || durationSec.value || 1;
    const srcDur = probed.durationMs > 0 ? probed.durationMs / 1000 : Math.max(1, maxDur);
    const start = Math.max(0, Math.min(maxDur - 0.2, Math.max(trimStartSec.value, currentTimeSec.value)));
    const end = Math.min(maxDur, start + srcDur);
    const id = `at_${Date.now()}`;

    audioTracks.value.push({
      id,
      sourcePath: probed.relPath,
      title: probed.title,
      sourceDurationSec: Number(srcDur.toFixed(2)),
      trimInSec: 0,
      startSec: Number(start.toFixed(2)),
      endSec: Number(Math.max(start + 0.2, end).toFixed(2)),
      volume: 1,
      muted: false,
    });
    selectedAudioTrackId.value = id;
    toast.success(t("editor.audioAdded"));
  } catch (err) {
    toast.error(t("editor.trackAddFailed", { err: String(err) }));
  }
}

// ==================== Logical Audio/Video Detachment (0ms, 0 copy) ====================

function detachMainVideoAudio() {
  if (!draft.value || !isVideo.value) return;
  if (!draft.value.hasAudio) {
    toast.warning(t("editor.noAudioStream"));
    return;
  }
  if (mainAudioDetached.value) return;
  mainAudioDetached.value = true;
  applyMainAudioProps();

  const id = `at_main_${Date.now()}`;
  audioTracks.value.push({
    id,
    sourcePath: draft.value.tempRelPath,
    title: t("timeline.detachedShort"),
    sourceDurationSec: Number(durationSec.value.toFixed(2)),
    trimInSec: Number(trimStartSec.value.toFixed(2)),
    startSec: Number(trimStartSec.value.toFixed(2)),
    endSec: Number(trimEndSec.value.toFixed(2)),
    volume: mainAudioVolume.value,
    muted: false,
  });
  selectedAudioTrackId.value = id;
  syncSubTracks(currentTimeSec.value, isPlaying.value);
  toast.success(t("editor.audioDetachedToast"));
}

function restoreMainVideoAudio() {
  mainAudioDetached.value = false;
  applyMainAudioProps();
}

function detachVideoTrackAudio(videoTrackId: string) {
  const vt = videoTracks.value.find((v) => v.id === videoTrackId);
  if (!vt) return;
  if (!vt.hasAudio) {
    toast.warning(t("editor.noAudioStream"));
    return;
  }
  if (vt.audioDetached) return;
  vt.audioDetached = true;

  const id = `at_vt_${Date.now()}`;
  audioTracks.value.push({
    id,
    sourcePath: vt.sourcePath,
    title: `${vt.title} (${t("timeline.detachedShort")})`,
    sourceDurationSec: vt.sourceDurationSec,
    trimInSec: vt.trimInSec,
    startSec: vt.startSec,
    endSec: vt.endSec,
    volume: vt.volume,
    muted: false,
  });
  selectedAudioTrackId.value = id;
  syncSubTracks(currentTimeSec.value, isPlaying.value);
  toast.success(t("editor.audioDetachedToast"));
}

// ==================== Track Update / Remove Handlers ====================

function handleUpdateOverlayTime(payload: { id: string; startSec: number; endSec: number }) {
  const target = overlays.value.find((o) => o.id === payload.id);
  if (!target) return;
  target.startSec = payload.startSec;
  target.endSec = payload.endSec;
}

function handleUpdateVideoTrackTime(payload: { id: string; startSec: number; endSec: number }) {
  const target = videoTracks.value.find((v) => v.id === payload.id);
  if (!target) return;
  target.startSec = payload.startSec;
  target.endSec = payload.endSec;
}

function handleUpdateAudioTrackTime(payload: { id: string; startSec: number; endSec: number }) {
  const target = audioTracks.value.find((a) => a.id === payload.id);
  if (!target) return;
  target.startSec = payload.startSec;
  target.endSec = payload.endSec;
}

function removeOverlay(id: string) {
  overlays.value = overlays.value.filter((o) => o.id !== id);
  if (selectedOverlayId.value === id) {
    selectedOverlayId.value = overlays.value[0]?.id ?? null;
  }
}

function removeVideoTrack(id: string) {
  videoTrackEls.get(id)?.pause();
  videoTrackEls.delete(id);
  videoTracks.value = videoTracks.value.filter((v) => v.id !== id);
  if (selectedVideoTrackId.value === id) {
    selectedVideoTrackId.value = videoTracks.value[0]?.id ?? null;
  }
}

function removeAudioTrack(id: string) {
  audioTrackEls.get(id)?.pause();
  audioTrackEls.delete(id);
  audioTracks.value = audioTracks.value.filter((a) => a.id !== id);
  if (selectedAudioTrackId.value === id) {
    selectedAudioTrackId.value = audioTracks.value[0]?.id ?? null;
  }
}

function toggleMuteAudioTrack(id: string) {
  const target = audioTracks.value.find((a) => a.id === id);
  if (!target) return;
  target.muted = !target.muted;
  syncSubTracks(currentTimeSec.value, isPlaying.value);
}

// ==================== Stage Drag & Resize (shared for Image & Video overlays) ====================

let activeDragCleanup: (() => void) | null = null;

function startDragStageRect(
  box: { id: string; xRatio: number; yRatio: number; wRatio: number; hRatio: number },
  kind: "overlay" | "video",
  mode: "move" | "resize",
  ev: PointerEvent
) {
  if (ev.button !== 0) return;
  ev.preventDefault();
  ev.stopPropagation();
  activeDragCleanup?.();
  if (kind === "overlay") selectedOverlayId.value = box.id;
  else selectedVideoTrackId.value = box.id;

  const stage = stageRef.value;
  if (!stage) return;
  const rect = stage.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return;
  const startX = ev.clientX;
  const startY = ev.clientY;
  const orig = {
    x: box.xRatio,
    y: box.yRatio,
    w: box.wRatio,
    h: box.hRatio,
  };

  const origPxW = Math.max(1, orig.w * rect.width);
  const origPxH = Math.max(1, orig.h * rect.height);
  const origAspect = origPxW / origPxH;

  const onMove = (e: PointerEvent) => {
    const dx = (e.clientX - startX) / rect.width;
    const dy = (e.clientY - startY) / rect.height;
    if (mode === "move") {
      box.xRatio = Math.min(1 - box.wRatio, Math.max(0, orig.x + dx));
      box.yRatio = Math.min(1 - box.hRatio, Math.max(0, orig.y + dy));
    } else if (e.shiftKey) {
      box.wRatio = Math.min(1 - box.xRatio, Math.max(0.04, orig.w + dx));
      box.hRatio = Math.min(1 - box.yRatio, Math.max(0.04, orig.h + dy));
    } else {
      let nextW = Math.min(1 - box.xRatio, Math.max(0.04, orig.w + dx));
      let nextH = (nextW * rect.width) / origAspect / rect.height;
      const maxH = 1 - box.yRatio;
      if (nextH > maxH) {
        nextH = maxH;
        nextW = (nextH * rect.height * origAspect) / rect.width;
      }
      if (nextH < 0.04) {
        nextH = 0.04;
        nextW = Math.min(1 - box.xRatio, (nextH * rect.height * origAspect) / rect.width);
      }
      box.wRatio = nextW;
      box.hRatio = nextH;
    }
  };
  const cleanup = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", cleanup);
    activeDragCleanup = null;
  };
  activeDragCleanup = cleanup;
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", cleanup);
}

// ==================== Export & Cleanup ====================

async function releaseAllExternalTokens() {
  if (externalMediaTokens.size === 0) return;
  const list = Array.from(externalMediaTokens);
  externalMediaTokens.clear();
  try {
    await api.releaseExternalMediaTokens(list);
  } catch {
    // ignore
  }
}

async function handleExport() {
  if (!draft.value) return;
  const didUnloadForFastSave = canFastNativeSave.value;
  stopSyncLoop();
  pauseAllSubTracks();
  if (didUnloadForFastSave) {
    const el = getMediaEl();
    if (el) {
      el.pause();
      el.removeAttribute("src");
      el.load();
    }
    isPlaying.value = false;
  }
  exporting.value = true;
  exportProgress.value = 0;
  exportStage.value = didUnloadForFastSave
    ? t("editor.fastSavingStage")
    : t("editor.exportingStage");
  try {
    const rec = await api.exportRecordedMedia({
      sessionId: draft.value.sessionId,
      mode: draft.value.mode,
      tempRelPath: draft.value.tempRelPath,
      format: format.value,
      targetWidth: isVideo.value ? resolvedTargetDims.value.width : null,
      targetHeight: isVideo.value ? resolvedTargetDims.value.height : null,
      targetFps: isVideo.value ? targetFps.value : null,
      quality: quality.value,
      trimStartSec: trimStartSec.value,
      trimEndSec: trimEndSec.value,
      overlays: isVideo.value ? overlays.value : [],
      videoTracks: isVideo.value ? videoTracks.value : [],
      audioTracks: audioTracks.value,
      mainAudioMuted: mainAudioMuted.value || mainAudioDetached.value,
      mainAudioVolume: mainAudioVolume.value,
      title: title.value.trim() || undefined,
      fastNativeSave: didUnloadForFastSave,
    });
    exportedCount.value++;
    toast.success(
      t("editor.exportedToast", { title: rec.title, size: formatBytes(rec.byteSize) })
    );
    if (didUnloadForFastSave) {
      try {
        await api.finishRecordingEditor(
          draft.value.sessionId,
          draft.value.tempRelPath,
          Array.from(stagedOverlayPaths)
        );
      } catch {
        // ignore cleanup errors on close
      }
      await releaseAllExternalTokens();
      await getCurrentWindow().close();
    }
  } catch (err) {
    toast.error(t("editor.exportFailed", { err: String(err) }));
    if (didUnloadForFastSave) {
      reloadMediaPreview();
    }
  } finally {
    exporting.value = false;
  }
}

async function handleFinishAndClean() {
  stopSyncLoop();
  pauseAllSubTracks();
  const el = getMediaEl();
  if (el) {
    el.pause();
    el.removeAttribute("src");
    el.load();
  }
  try {
    if (draft.value) {
      await api.finishRecordingEditor(
        draft.value.sessionId,
        draft.value.tempRelPath,
        Array.from(stagedOverlayPaths)
      );
    }
    await releaseAllExternalTokens();
  } catch {
    // Always allow closing the editor window
  } finally {
    await getCurrentWindow().close();
  }
}

onMounted(async () => {
  try {
    draft.value = await api.getRecordingDraft(props.sessionId);
    if (draft.value.tempRelPath.startsWith("ext/")) {
      externalMediaTokens.add(draft.value.tempRelPath);
    }
    if (draft.value.mode === "audio") {
      format.value = "m4a";
    } else {
      format.value = "mp4";
      targetFps.value = draft.value.fps || 60;
    }
    durationSec.value = Math.max(0.5, Number((draft.value.durationMs / 1000).toFixed(2)));
    trimEndSec.value = durationSec.value;
  } catch (err) {
    toast.error(t("editor.loadDraftFailed", { err: String(err) }));
  }
  unlistenProgress = await safeListen<ExportProgressEvent>("export-progress", (ev) => {
    if (ev.sessionId === props.sessionId) {
      exportProgress.value = ev.percent;
      exportStage.value = ev.stage;
    }
  });
  try {
    const win = getCurrentWindow();
    isMaximized.value = await win.isMaximized();
    unlistenResize = await win.onResized(async () => {
      try {
        isMaximized.value = await win.isMaximized();
      } catch {
        // ignore
      }
    });
  } catch {
    // ignore
  }
});

onBeforeUnmount(() => {
  stopSyncLoop();
  pauseAllSubTracks();
  activeDragCleanup?.();
  unlistenProgress?.();
  unlistenResize?.();
  void releaseAllExternalTokens();
  const el = getMediaEl();
  if (el) {
    el.pause();
    el.removeAttribute("src");
    el.load();
  }
});
</script>

<template>
  <div class="w-full h-full app-surface flex flex-col overflow-hidden border border-[var(--border-subtle)]">
    <!-- Integrated frameless header -->
    <header
      data-tauri-drag-region
      class="h-11 pl-4 pr-1 bg-[var(--bg-sidebar)] border-b border-[var(--border-subtle)] flex items-center justify-between select-none shrink-0"
      @dblclick.self="toggleMaximizeEditor"
    >
      <div data-tauri-drag-region class="flex items-center gap-2.5 min-w-0">
        <AppIcon name="scissors" :size="16" class="text-[var(--accent)] pointer-events-none" />
        <span data-tauri-drag-region class="text-[14px] font-semibold truncate">
          {{ isVideo ? t("editor.titleVideo") : t("editor.titleAudio") }}
        </span>
        <span v-if="draft" data-tauri-drag-region class="text-[12px] text-[var(--text-muted)] font-mono truncate">
          {{ t("editor.masterMeta", { size: formatBytes(draft.byteSize) }) }}
          <template v-if="isVideo && draft.width > 0">
            · {{ draft.width }}×{{ draft.height }} {{ draft.fps || 60 }}fps
          </template>
        </span>
      </div>
      <div class="flex items-center gap-1 h-full shrink-0">
        <AppButton size="xs" variant="danger" class="mr-2" @click="handleFinishAndClean">
          {{ exportedCount > 0 ? t("editor.finishAndClean") : t("editor.discardAndClean") }}
        </AppButton>
        <button
          type="button"
          :title="t('common.minimize')"
          class="w-9 h-full flex items-center justify-center text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] transition-colors cursor-pointer"
          @click="minimizeEditor"
        >
          <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.3">
            <line x1="2" y1="6" x2="10" y2="6" />
          </svg>
        </button>
        <button
          type="button"
          :title="isMaximized ? t('common.restoreWindow') : t('common.maximize')"
          class="w-9 h-full flex items-center justify-center text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] transition-colors cursor-pointer"
          @click="toggleMaximizeEditor"
        >
          <svg
            v-if="isMaximized"
            width="11"
            height="11"
            viewBox="0 0 12 12"
            fill="none"
            stroke="currentColor"
            stroke-width="1.2"
          >
            <rect x="2" y="3.5" width="6.5" height="6.5" rx="0.8" />
            <path d="M3.8 3.5V2.3c0-.4.3-.8.8-.8h5.1c.4 0 .8.3.8.8v5.1c0 .4-.3.8-.8.8H8.5" />
          </svg>
          <svg
            v-else
            width="11"
            height="11"
            viewBox="0 0 12 12"
            fill="none"
            stroke="currentColor"
            stroke-width="1.2"
          >
            <rect x="2" y="2" width="8" height="8" rx="1" />
          </svg>
        </button>
        <button
          type="button"
          :title="t('common.close')"
          class="w-10 h-full flex items-center justify-center text-[var(--text-secondary)] hover:bg-[var(--danger)] hover:text-white transition-colors cursor-pointer"
          @click="handleFinishAndClean"
        >
          <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.35">
            <line x1="2.5" y1="2.5" x2="9.5" y2="9.5" />
            <line x1="9.5" y1="2.5" x2="2.5" y2="9.5" />
          </svg>
        </button>
      </div>
    </header>

    <!-- Main editor workspace -->
    <div class="flex-1 flex min-h-0 overflow-hidden">
      <!-- Left: Preview stage + multi-track timeline -->
      <div class="flex-1 p-4 flex flex-col gap-3 min-w-0">
        <!-- Video stage -->
        <div
          v-if="isVideo && draft"
          class="flex-1 bg-black rounded-xl border border-[var(--border-subtle)] flex items-center justify-center overflow-hidden p-2 relative"
        >
          <div ref="stageRef" class="relative max-w-full max-h-full inline-flex">
            <video
              :key="mediaReloadKey"
              ref="videoRef"
              :src="`${toMediaUrl(draft.tempRelPath)}?r=${mediaReloadKey}`"
              preload="auto"
              playsinline
              class="max-w-full max-h-[44vh] block rounded"
              @loadedmetadata="onLoadedMetadata"
              @timeupdate="onTimeUpdate"
              @play="isPlaying = true"
              @pause="isPlaying = false"
              @ended="
                isPlaying = false;
                pauseAllSubTracks();
              "
              @error="onMediaError"
              @click="togglePlay"
            />

            <!-- Real-time additional video track layers (mounted with metadata preload, visible in time range) -->
            <div
              v-for="vt in videoTracks"
              :key="vt.id"
              v-show="currentTimeSec >= vt.startSec && currentTimeSec <= vt.endSec"
              class="absolute cursor-move border-2 transition-colors overflow-hidden"
              :class="
                selectedVideoTrackId === vt.id
                  ? 'border-sky-400 shadow-lg'
                  : 'border-sky-400/50 hover:border-sky-300'
              "
              :style="{
                left: `${vt.xRatio * 100}%`,
                top: `${vt.yRatio * 100}%`,
                width: `${vt.wRatio * 100}%`,
                height: `${vt.hRatio * 100}%`,
                opacity: vt.opacity,
              }"
              @pointerdown="(e) => startDragStageRect(vt, 'video', 'move', e)"
            >
              <video
                :ref="(el) => setVideoTrackEl(vt.id, el)"
                :src="toMediaUrl(vt.sourcePath)"
                preload="metadata"
                playsinline
                class="w-full h-full object-contain pointer-events-none block bg-black/40"
              />
              <div
                class="absolute -bottom-1.5 -right-1.5 w-3.5 h-3.5 rounded-sm bg-sky-400 cursor-nwse-resize"
                :title="t('editor.resizeHint')"
                @pointerdown="(e) => startDragStageRect(vt, 'video', 'resize', e)"
              />
            </div>

            <!-- Real-time inserted image overlay layers -->
            <div
              v-for="ov in visibleOverlaysNow"
              :key="ov.id"
              class="absolute cursor-move border-2 transition-colors"
              :class="
                selectedOverlayId === ov.id
                  ? 'border-amber-400 shadow-lg'
                  : 'border-amber-400/50 hover:border-amber-300'
              "
              :style="{
                left: `${ov.xRatio * 100}%`,
                top: `${ov.yRatio * 100}%`,
                width: `${ov.wRatio * 100}%`,
                height: `${ov.hRatio * 100}%`,
                opacity: ov.opacity,
              }"
              @pointerdown="(e) => startDragStageRect(ov, 'overlay', 'move', e)"
            >
              <img
                :src="ov.previewUrl || toMediaUrl(ov.imagePath)"
                draggable="false"
                class="w-full h-full object-contain pointer-events-none"
              />
              <div
                class="absolute -bottom-1.5 -right-1.5 w-3.5 h-3.5 rounded-sm bg-amber-400 cursor-nwse-resize"
                :title="t('editor.resizeHint')"
                @pointerdown="(e) => startDragStageRect(ov, 'overlay', 'resize', e)"
              />
            </div>
          </div>

          <div
            v-if="mediaError"
            class="absolute inset-0 bg-black/80 flex flex-col items-center justify-center gap-3 p-6 text-center"
          >
            <div class="text-sm text-amber-300 font-medium">{{ mediaError }}</div>
            <AppButton size="xs" variant="primary" @click="reloadMediaPreview">
              {{ t("editor.reloadPreview") }}
            </AppButton>
          </div>
        </div>

        <!-- Audio stage -->
        <div
          v-else-if="draft"
          class="flex-1 panel-card flex flex-col items-center justify-center gap-4 p-6"
        >
          <div class="w-16 h-16 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center">
            <AppIcon name="mic" :size="30" />
          </div>
          <audio
            :key="mediaReloadKey"
            ref="audioRef"
            :src="`${toMediaUrl(draft.tempRelPath)}?r=${mediaReloadKey}`"
            preload="auto"
            @loadedmetadata="onLoadedMetadata"
            @timeupdate="onTimeUpdate"
            @play="isPlaying = true"
            @pause="isPlaying = false"
            @ended="
              isPlaying = false;
              pauseAllSubTracks();
            "
            @error="onMediaError"
          />
          <div class="text-xs text-[var(--text-secondary)]">
            {{ t("editor.audioTrimHint") }}
          </div>
        </div>

        <!-- Hidden synchronized <audio> elements for multi-audio tracks -->
        <div class="hidden">
          <audio
            v-for="at in audioTracks"
            :key="at.id"
            :ref="(el) => setAudioTrackEl(at.id, el)"
            :src="toMediaUrl(at.sourcePath)"
            preload="metadata"
          />
        </div>

        <!-- Transport + Multi-Track Timeline -->
        <div class="panel-card p-3 space-y-2.5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-1.5">
              <AppButton size="xs" variant="primary" @click="togglePlay">
                <AppIcon :name="isPlaying ? 'pause' : 'play'" :size="12" />
                {{ isPlaying ? t("recorder.pause") : t("editor.playPreview") }}
              </AppButton>
              <AppButton
                size="xs"
                variant="ghost"
                @click="
                  trimStartSec = 0;
                  trimEndSec = durationSec;
                "
              >
                {{ t("editor.resetTrim") }}
              </AppButton>
            </div>

            <div class="flex flex-wrap items-center gap-1.5">
              <AppButton v-if="isVideo" size="xs" @click="addVideoTrack">
                <AppIcon name="film" :size="12" /> {{ t("editor.addVideoTrack") }}
              </AppButton>
              <AppButton v-if="isVideo" size="xs" @click="addImageOverlay">
                <AppIcon name="layers" :size="12" /> {{ t("editor.insertImage") }}
              </AppButton>
              <AppButton size="xs" @click="addAudioTrack">
                <AppIcon name="music" :size="12" /> {{ t("editor.addAudioTrack") }}
              </AppButton>
            </div>
          </div>

          <TrimTimeline
            :duration-sec="durationSec"
            :current-time-sec="currentTimeSec"
            v-model:trim-start-sec="trimStartSec"
            v-model:trim-end-sec="trimEndSec"
            :is-video="isVideo"
            :main-has-audio="draft?.hasAudio"
            :main-audio-detached="mainAudioDetached"
            :overlays="isVideo ? overlays : []"
            :selected-overlay-id="selectedOverlayId"
            :video-tracks="isVideo ? videoTracks : []"
            :selected-video-track-id="selectedVideoTrackId"
            :audio-tracks="audioTracks"
            :selected-audio-track-id="selectedAudioTrackId"
            @seek="seekTo"
            @select-overlay="selectedOverlayId = $event"
            @update-overlay-time="handleUpdateOverlayTime"
            @select-video-track="selectedVideoTrackId = $event"
            @update-video-track-time="handleUpdateVideoTrackTime"
            @detach-video-track-audio="detachVideoTrackAudio"
            @remove-video-track="removeVideoTrack"
            @select-audio-track="selectedAudioTrackId = $event"
            @update-audio-track-time="handleUpdateAudioTrackTime"
            @toggle-mute-audio-track="toggleMuteAudioTrack"
            @remove-audio-track="removeAudioTrack"
            @detach-main-audio="detachMainVideoAudio"
            @restore-main-audio="restoreMainVideoAudio"
          />
        </div>
      </div>

      <!-- Right sidebar: Track Inspectors + Export parameters -->
      <aside
        class="w-80 shrink-0 border-l border-[var(--border-subtle)] bg-[var(--bg-sidebar)] p-4 overflow-y-auto flex flex-col gap-3.5"
      >
        <!-- Main Track Audio Control (quick detach/mute/volume) -->
        <div v-if="draft && draft.hasAudio" class="elevated-card p-2.5 space-y-2 text-[11px]">
          <div class="flex items-center justify-between">
            <span class="font-semibold text-xs">
              {{ isVideo ? t("editor.mainVideoTrack") : t("editor.mainAudioTrack") }}
            </span>
            <div class="flex items-center gap-1.5">
              <button
                v-if="isVideo && !mainAudioDetached"
                type="button"
                class="text-[var(--accent)] hover:underline cursor-pointer"
                @click="detachMainVideoAudio"
              >
                {{ t("editor.detachAudio") }}
              </button>
              <button
                v-else-if="isVideo && mainAudioDetached"
                type="button"
                class="text-amber-400 hover:underline cursor-pointer"
                @click="restoreMainVideoAudio"
              >
                {{ t("editor.restoreAudio") }}
              </button>
            </div>
          </div>

          <div v-if="!mainAudioDetached" class="flex items-center justify-between gap-2 text-[10.5px] text-[var(--text-muted)]">
            <button
              type="button"
              class="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-[var(--bg-surface)] border border-[var(--border-subtle)] cursor-pointer"
              @click="mainAudioMuted = !mainAudioMuted"
            >
              <AppIcon :name="mainAudioMuted ? 'volume-off' : 'volume'" :size="11" />
              {{ mainAudioMuted ? t("editor.unmuteTrack") : t("editor.muteTrack") }}
            </button>
            <div class="flex items-center gap-1.5">
              <span>{{ t("editor.volume", { pct: Math.round(mainAudioVolume * 100) }) }}</span>
              <input
                v-model.number="mainAudioVolume"
                type="range"
                min="0"
                max="1.5"
                step="0.05"
                class="w-20 accent-[var(--accent)]"
              />
            </div>
          </div>
          <div v-else class="text-[10.5px] text-amber-400/90">
            {{ t("editor.audioDetachedBadge") }}
          </div>
        </div>

        <!-- Video Tracks Inspector -->
        <div v-if="isVideo && videoTracks.length > 0" class="elevated-card p-2.5 space-y-2">
          <div class="text-xs font-semibold text-sky-400">
            {{ t("editor.videoTracks", { n: videoTracks.length }) }}
          </div>
          <div class="space-y-1.5">
            <div
              v-for="(vt, idx) in videoTracks"
              :key="vt.id"
              class="p-2 rounded border text-[11px] space-y-1.5 cursor-pointer"
              :class="
                selectedVideoTrackId === vt.id
                  ? 'border-sky-400/70 bg-sky-500/10'
                  : 'border-[var(--border-subtle)] bg-[var(--bg-surface)]'
              "
              @click="
                selectedVideoTrackId = vt.id;
                seekTo(vt.startSec);
              "
            >
              <div class="flex items-center justify-between gap-2">
                <span class="font-medium text-sky-300 truncate">
                  #{{ idx + 1 }} {{ vt.title }}
                </span>
                <div class="flex items-center gap-2 shrink-0">
                  <button
                    v-if="vt.hasAudio && !vt.audioDetached"
                    type="button"
                    class="text-[var(--accent)] hover:underline cursor-pointer"
                    @click.stop="detachVideoTrackAudio(vt.id)"
                  >
                    {{ t("editor.detachAudio") }}
                  </button>
                  <button
                    type="button"
                    class="text-[var(--danger)] hover:underline cursor-pointer"
                    @click.stop="removeVideoTrack(vt.id)"
                  >
                    {{ t("editor.remove") }}
                  </button>
                </div>
              </div>
              <div class="grid grid-cols-3 gap-1">
                <label class="space-y-0.5">
                  <span class="text-[10px] text-[var(--text-muted)]">{{ t("editor.startSec") }}</span>
                  <input
                    v-model.number="vt.startSec"
                    type="number"
                    step="0.1"
                    min="0"
                    :max="durationSec"
                    class="w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                  />
                </label>
                <label class="space-y-0.5">
                  <span class="text-[10px] text-[var(--text-muted)]">{{ t("editor.endSec") }}</span>
                  <input
                    v-model.number="vt.endSec"
                    type="number"
                    step="0.1"
                    :min="vt.startSec"
                    :max="durationSec"
                    class="w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                  />
                </label>
                <label class="space-y-0.5">
                  <span class="text-[10px] text-[var(--text-muted)]">{{ t("editor.clipOffset") }}</span>
                  <input
                    v-model.number="vt.trimInSec"
                    type="number"
                    step="0.1"
                    min="0"
                    :max="vt.sourceDurationSec"
                    class="w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                  />
                </label>
              </div>
              <label class="flex items-center justify-between gap-2 text-[10px] text-[var(--text-muted)]">
                <span>{{ t("editor.opacity", { pct: Math.round(vt.opacity * 100) }) }}</span>
                <input
                  v-model.number="vt.opacity"
                  type="range"
                  min="0.1"
                  max="1"
                  step="0.05"
                  class="w-24 accent-sky-400"
                />
              </label>
              <div
                v-if="vt.hasAudio && !vt.audioDetached"
                class="flex items-center justify-between gap-2 text-[10px] text-[var(--text-muted)]"
              >
                <button
                  type="button"
                  class="px-1.5 py-0.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] cursor-pointer"
                  @click.stop="vt.muted = !vt.muted"
                >
                  {{ vt.muted ? t("editor.unmuteTrack") : t("editor.muteTrack") }}
                </button>
                <div class="flex items-center gap-1.5">
                  <span>{{ t("editor.volume", { pct: Math.round(vt.volume * 100) }) }}</span>
                  <input
                    v-model.number="vt.volume"
                    type="range"
                    min="0"
                    max="1.5"
                    step="0.05"
                    class="w-20 accent-sky-400"
                  />
                </div>
              </div>
            </div>
          </div>
        </div>

        <!-- Audio Tracks Inspector -->
        <div v-if="audioTracks.length > 0" class="elevated-card p-2.5 space-y-2">
          <div class="text-xs font-semibold text-emerald-400">
            {{ t("editor.audioTracks", { n: audioTracks.length }) }}
          </div>
          <div class="space-y-1.5">
            <div
              v-for="(at, idx) in audioTracks"
              :key="at.id"
              class="p-2 rounded border text-[11px] space-y-1.5 cursor-pointer"
              :class="
                selectedAudioTrackId === at.id
                  ? 'border-emerald-400/70 bg-emerald-500/10'
                  : 'border-[var(--border-subtle)] bg-[var(--bg-surface)]'
              "
              @click="
                selectedAudioTrackId = at.id;
                seekTo(at.startSec);
              "
            >
              <div class="flex items-center justify-between gap-2">
                <span class="font-medium text-emerald-300 truncate">
                  #{{ idx + 1 }} {{ at.title }}
                </span>
                <button
                  type="button"
                  class="text-[var(--danger)] hover:underline cursor-pointer shrink-0"
                  @click.stop="removeAudioTrack(at.id)"
                >
                  {{ t("editor.remove") }}
                </button>
              </div>
              <div class="grid grid-cols-3 gap-1">
                <label class="space-y-0.5">
                  <span class="text-[10px] text-[var(--text-muted)]">{{ t("editor.startSec") }}</span>
                  <input
                    v-model.number="at.startSec"
                    type="number"
                    step="0.1"
                    min="0"
                    :max="durationSec"
                    class="w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                  />
                </label>
                <label class="space-y-0.5">
                  <span class="text-[10px] text-[var(--text-muted)]">{{ t("editor.endSec") }}</span>
                  <input
                    v-model.number="at.endSec"
                    type="number"
                    step="0.1"
                    :min="at.startSec"
                    :max="durationSec"
                    class="w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                  />
                </label>
                <label class="space-y-0.5">
                  <span class="text-[10px] text-[var(--text-muted)]">{{ t("editor.clipOffset") }}</span>
                  <input
                    v-model.number="at.trimInSec"
                    type="number"
                    step="0.1"
                    min="0"
                    :max="at.sourceDurationSec"
                    class="w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                  />
                </label>
              </div>
              <div class="flex items-center justify-between gap-2 text-[10px] text-[var(--text-muted)]">
                <button
                  type="button"
                  class="px-1.5 py-0.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] cursor-pointer"
                  @click.stop="toggleMuteAudioTrack(at.id)"
                >
                  {{ at.muted ? t("editor.unmuteTrack") : t("editor.muteTrack") }}
                </button>
                <div class="flex items-center gap-1.5">
                  <span>{{ t("editor.volume", { pct: Math.round(at.volume * 100) }) }}</span>
                  <input
                    v-model.number="at.volume"
                    type="range"
                    min="0"
                    max="1.5"
                    step="0.05"
                    class="w-20 accent-emerald-400"
                  />
                </div>
              </div>
            </div>
          </div>
        </div>

        <!-- Inserted Image Overlays Inspector -->
        <div v-if="isVideo && overlays.length > 0" class="elevated-card p-2.5 space-y-2">
          <div class="flex items-center justify-between text-xs font-semibold text-amber-400">
            <span>{{ t("editor.imageTrackList", { n: overlays.length }) }}</span>
          </div>

          <div class="space-y-1.5">
            <div
              v-for="(ov, idx) in overlays"
              :key="ov.id"
              class="p-2 rounded border text-[11px] space-y-1.5 cursor-pointer"
              :class="
                selectedOverlayId === ov.id
                  ? 'border-amber-400/70 bg-amber-500/10'
                  : 'border-[var(--border-subtle)] bg-[var(--bg-surface)]'
              "
              @click="
                selectedOverlayId = ov.id;
                seekTo(ov.startSec);
              "
            >
              <div class="flex items-center justify-between">
                <span class="font-medium text-amber-300">{{ t("editor.imageIndex", { n: idx + 1 }) }}</span>
                <button
                  type="button"
                  class="text-[var(--danger)] hover:underline cursor-pointer"
                  @click.stop="removeOverlay(ov.id)"
                >
                  {{ t("editor.remove") }}
                </button>
              </div>
              <div class="grid grid-cols-2 gap-1.5">
                <label class="space-y-0.5">
                  <span class="text-[10px] text-[var(--text-muted)]">{{ t("editor.startSec") }}</span>
                  <input
                    v-model.number="ov.startSec"
                    type="number"
                    step="0.1"
                    min="0"
                    :max="durationSec"
                    class="w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                  />
                </label>
                <label class="space-y-0.5">
                  <span class="text-[10px] text-[var(--text-muted)]">{{ t("editor.endSec") }}</span>
                  <input
                    v-model.number="ov.endSec"
                    type="number"
                    step="0.1"
                    :min="ov.startSec"
                    :max="durationSec"
                    class="w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                  />
                </label>
              </div>
              <label class="flex items-center justify-between gap-2 text-[10px] text-[var(--text-muted)]">
                <span>{{ t("editor.opacity", { pct: Math.round(ov.opacity * 100) }) }}</span>
                <input
                  v-model.number="ov.opacity"
                  type="range"
                  min="0.1"
                  max="1"
                  step="0.05"
                  class="w-24 accent-amber-400"
                />
              </label>
            </div>
          </div>
        </div>

        <!-- Export Settings -->
        <div class="space-y-3 text-[13px]">
          <h4 class="text-[14.5px] font-semibold">{{ t("editor.exportSettings") }}</h4>

          <label class="block space-y-1">
            <span class="text-[12px] text-[var(--text-muted)]">{{ t("editor.saveName") }}</span>
            <input
              v-model="title"
              type="text"
              :placeholder="t('editor.saveNamePlaceholder')"
              class="w-full h-8.5 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)]"
            />
          </label>

          <label class="block space-y-1">
            <span class="text-[12px] text-[var(--text-muted)]">{{ t("editor.exportFormat") }}</span>
            <select
              v-model="format"
              class="w-full h-8.5 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
              @change="onFormatChange"
            >
              <template v-if="isVideo">
                <option value="mp4">{{ t("editor.formatMp4") }}</option>
                <option value="gif">{{ t("editor.formatGif") }}</option>
              </template>
              <template v-else>
                <option value="m4a">{{ t("editor.formatM4a") }}</option>
                <option value="mp3">MP3</option>
                <option value="wav">{{ t("editor.formatWav") }}</option>
              </template>
            </select>
          </label>

          <template v-if="isVideo">
            <label class="block space-y-1">
              <span class="text-[12px] text-[var(--text-muted)]">{{ t("editor.outputRes") }}</span>
              <select
                v-model="resolutionKey"
                class="w-full h-8.5 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
              >
                <option v-for="r in availableResolutions" :key="r.key" :value="r.key">
                  {{ r.label }}
                </option>
              </select>
            </label>

            <label class="block space-y-1">
              <span class="text-[12px] text-[var(--text-muted)]">{{ t("editor.outputFps") }}</span>
              <select
                v-model.number="targetFps"
                class="w-full h-8.5 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
              >
                <option v-for="f in availableFps" :key="f" :value="f">
                  {{ f }} fps
                </option>
              </select>
            </label>
          </template>

          <label class="block space-y-1">
            <span class="text-[12px] text-[var(--text-muted)]">{{ t("editor.quality") }}</span>
            <select
              v-model="quality"
              class="w-full h-8.5 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
            >
              <option value="high">{{ t("editor.qualityHigh") }}</option>
              <option value="medium">{{ t("editor.qualityMedium") }}</option>
              <option value="compact">{{ t("editor.qualityCompact") }}</option>
            </select>
          </label>

          <div
            v-if="gifTooHeavyWarning"
            class="p-2 rounded bg-amber-500/15 border border-amber-500/35 text-[11px] text-amber-300"
          >
            {{ t("editor.gifWarning") }}
          </div>

          <!-- Size estimate card -->
          <div class="elevated-card p-2.5 space-y-1">
            <div class="flex items-center justify-between">
              <span class="text-[11px] text-[var(--text-muted)]">
                {{ canFastNativeSave ? t("editor.fastNativeLabel") : t("editor.estimatedLabel") }}
              </span>
              <span class="text-sm font-mono font-bold text-[var(--accent)]">
                {{ canFastNativeSave ? "" : t("editor.approxPrefix") }}{{ formatBytes(estimatedSizeBytes) }}
              </span>
            </div>
            <div class="text-[10px] text-[var(--text-muted)]">
              {{ t("editor.effectiveDuration", { dur: formatDuration(trimmedDurationSec, true) }) }}
              <template v-if="isVideo">
                · {{ resolvedTargetDims.width }}×{{ resolvedTargetDims.height }} {{ targetFps }}fps
              </template>
            </div>
          </div>

          <!-- Progress bar -->
          <div v-if="exporting" class="space-y-1">
            <div class="flex justify-between text-[11px] text-[var(--text-secondary)]">
              <span>{{ exportStage }}</span>
              <span>{{ Math.round(exportProgress) }}%</span>
            </div>
            <div class="h-1.5 rounded-full bg-[var(--bg-elevated)] overflow-hidden">
              <div
                class="h-full bg-[var(--accent)] transition-all"
                :style="{ width: `${exportProgress}%` }"
              />
            </div>
          </div>

          <AppButton
            variant="primary"
            size="md"
            class="w-full"
            :disabled="exporting"
            @click="handleExport"
          >
            <AppIcon name="download" :size="14" />
            {{
              canFastNativeSave
                ? t("editor.fastSaveBtn")
                : t("editor.exportBtn", { fmt: format.toUpperCase() })
            }}
          </AppButton>

          <p class="text-[10px] text-[var(--text-muted)] leading-relaxed">
            {{ t("editor.multiExportHint") }}
          </p>
        </div>
      </aside>
    </div>
  </div>
</template>
