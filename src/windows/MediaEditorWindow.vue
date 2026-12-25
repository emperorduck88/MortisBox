<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openFileDialog, save as saveFileDialog } from "@tauri-apps/plugin-dialog";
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
const stageContainerRef = ref<HTMLDivElement | null>(null);
const stageRef = ref<HTMLDivElement | null>(null);

const isPlaying = ref(false);
const mediaError = ref("");
const mediaReloadKey = ref(0);
const sourceDurationSec = ref(0);
const mainStartSec = ref(0);
const mainEndSec = ref(0);
const mainTrimInSec = ref(0);
const currentTimeSec = ref(0);

// Project duration = rightmost end across main clip and all extra tracks (Jianying style)
const durationSec = computed(() => {
  let maxEnd = Math.max(0.5, mainEndSec.value);
  for (const ov of overlays.value) {
    if (ov.endSec > maxEnd) maxEnd = ov.endSec;
  }
  for (const vt of videoTracks.value) {
    if (vt.endSec > maxEnd) maxEnd = vt.endSec;
  }
  for (const at of audioTracks.value) {
    if (at.endSec > maxEnd) maxEnd = at.endSec;
  }
  return Number(maxEnd.toFixed(2));
});

const isMainClipEdited = computed(
  () =>
    mainStartSec.value > 0.05 ||
    mainTrimInSec.value > 0.05 ||
    (sourceDurationSec.value > 0 &&
      Math.abs(mainEndSec.value - mainStartSec.value - sourceDurationSec.value) > 0.05)
);

const mainMediaActiveNow = computed(
  () =>
    currentTimeSec.value >= mainStartSec.value - 0.01 &&
    currentTimeSec.value <= mainEndSec.value + 0.01
);

function isMainInRange(tSec: number): boolean {
  return tSec >= mainStartSec.value && tSec < mainEndSec.value;
}

function mainClipMediaTime(tSec: number): number {
  const maxSrc = Math.max(0, sourceDurationSec.value - 0.05);
  return Math.max(0, Math.min(maxSrc, mainTrimInSec.value + (tSec - mainStartSec.value)));
}

// Main track audio state
const mainAudioDetached = ref(false);
const mainAudioMuted = ref(false);
const mainAudioVolume = ref(1);

// Multi-track layers: Image overlays + Video tracks + Audio tracks
const overlays = ref<VideoImageOverlay[]>([]);
const selectedOverlayId = ref<string | null>(null);
const stagedOverlayPaths = new Set<string>();
const colorPickerOpen = ref(false);
const colorPickerBtnRef = ref<HTMLElement | null>(null);
const colorPickerPos = ref<{ right: number; bottom: number }>({ right: 20, bottom: 200 });
const customColorHex = ref("#000000");

function toggleColorPickerPopover() {
  if (colorPickerOpen.value) {
    colorPickerOpen.value = false;
    return;
  }
  const rect = colorPickerBtnRef.value?.getBoundingClientRect();
  if (rect) {
    colorPickerPos.value = {
      right: Math.max(8, window.innerWidth - rect.right),
      bottom: Math.max(8, window.innerHeight - rect.top + 6),
    };
  }
  colorPickerOpen.value = true;
}
const stageDisplayH = ref(360);
const stageBoxW = ref(0);
const stageBoxH = ref(0);
const stageAspect = ref(16 / 9);
let stageResizeObserver: ResizeObserver | null = null;

const fittedStageSize = computed(() => {
  const w = stageBoxW.value;
  const h = stageBoxH.value;
  if (w <= 0 || h <= 0) return null;
  const aspect = Math.max(0.1, stageAspect.value || 16 / 9);
  let fitW = w;
  let fitH = fitW / aspect;
  if (fitH > h) {
    fitH = h;
    fitW = fitH * aspect;
  }
  return {
    width: Math.max(1, Math.floor(fitW)),
    height: Math.max(1, Math.floor(fitH)),
  };
});

const fittedStageStyle = computed(() => {
  const sz = fittedStageSize.value;
  if (!sz) return { width: "100%", height: "100%" };
  return { width: `${sz.width}px`, height: `${sz.height}px` };
});

watch(fittedStageSize, (sz) => {
  if (sz && sz.height > 0) {
    stageDisplayH.value = sz.height;
  }
});

// Full-window preview, resizable preview/timeline split, inline stage text editing, and undo stack
const isFullPreview = ref(false);
const leftPaneRef = ref<HTMLDivElement | null>(null);
const timelineHeightPx = ref(208);
let cleanupSplitDrag: (() => void) | null = null;

const editingStageTextId = ref<string | null>(null);
let editingStageTextEl: HTMLTextAreaElement | null = null;

function setEditingStageTextRef(id: string, el: unknown) {
  if (editingStageTextId.value === id && el instanceof HTMLTextAreaElement) {
    editingStageTextEl = el;
  } else if (editingStageTextId.value === id && !el) {
    editingStageTextEl = null;
  }
}

function startStageTextEdit(ov: VideoImageOverlay) {
  if (ov.kind !== "text") return;
  pushUndoSnapshot();
  selectedOverlayId.value = ov.id;
  editingStageTextId.value = ov.id;
  void nextTick(() => {
    editingStageTextEl?.focus();
    editingStageTextEl?.select();
  });
}

function finishStageTextEdit() {
  editingStageTextId.value = null;
  editingStageTextEl = null;
}

const MAX_UNDO_STEPS = 40;
const undoStack = ref<string[]>([]);

function captureEditorSnapshot(): string {
  return JSON.stringify({
    mainStartSec: mainStartSec.value,
    mainEndSec: mainEndSec.value,
    mainTrimInSec: mainTrimInSec.value,
    mainAudioDetached: mainAudioDetached.value,
    mainAudioMuted: mainAudioMuted.value,
    mainAudioVolume: mainAudioVolume.value,
    overlays: overlays.value,
    videoTracks: videoTracks.value,
    audioTracks: audioTracks.value,
  });
}

function pushUndoSnapshot() {
  if (!draft.value) return;
  const snap = captureEditorSnapshot();
  if (undoStack.value[undoStack.value.length - 1] === snap) return;
  undoStack.value.push(snap);
  if (undoStack.value.length > MAX_UNDO_STEPS) {
    undoStack.value.shift();
  }
}

function undoLastAction() {
  if (undoStack.value.length === 0) return;
  const current = captureEditorSnapshot();
  let snap = undoStack.value.pop()!;
  while (snap === current && undoStack.value.length > 0) {
    snap = undoStack.value.pop()!;
  }
  if (snap === current) return;
  try {
    const parsed = JSON.parse(snap) as {
      mainStartSec: number;
      mainEndSec: number;
      mainTrimInSec: number;
      mainAudioDetached: boolean;
      mainAudioMuted: boolean;
      mainAudioVolume: number;
      overlays: VideoImageOverlay[];
      videoTracks: VideoTrackClip[];
      audioTracks: AudioTrackClip[];
    };
    finishStageTextEdit();
    mainStartSec.value = parsed.mainStartSec;
    mainEndSec.value = parsed.mainEndSec;
    mainTrimInSec.value = parsed.mainTrimInSec;
    if (currentTimeSec.value > durationSec.value) {
      currentTimeSec.value = durationSec.value;
    }
    mainAudioDetached.value = parsed.mainAudioDetached;
    mainAudioMuted.value = parsed.mainAudioMuted;
    mainAudioVolume.value = parsed.mainAudioVolume;
    overlays.value = parsed.overlays;
    videoTracks.value = parsed.videoTracks;
    audioTracks.value = parsed.audioTracks;
    if (selectedOverlayId.value && !overlays.value.some((o) => o.id === selectedOverlayId.value)) {
      selectedOverlayId.value = overlays.value[0]?.id ?? null;
    }
    if (selectedVideoTrackId.value && !videoTracks.value.some((v) => v.id === selectedVideoTrackId.value)) {
      selectedVideoTrackId.value = videoTracks.value[0]?.id ?? null;
    }
    if (selectedAudioTrackId.value && !audioTracks.value.some((a) => a.id === selectedAudioTrackId.value)) {
      selectedAudioTrackId.value = audioTracks.value[0]?.id ?? null;
    }
    applyMainAudioProps();
    void nextTick(() => {
      syncSubTracks(currentTimeSec.value, isPlaying.value);
    });
  } catch {
    // ignore corrupt snapshot
  }
}

function startSplitDrag(ev: PointerEvent) {
  if (ev.button !== 0 || !leftPaneRef.value) return;
  ev.preventDefault();
  cleanupSplitDrag?.();
  const startY = ev.clientY;
  const startH = timelineHeightPx.value;
  const containerH = leftPaneRef.value.getBoundingClientRect().height;
  const minH = 128;
  const maxH = Math.max(200, containerH - 130);
  document.documentElement.classList.add("nav-dragging");

  const onMove = (e: PointerEvent) => {
    const dy = startY - e.clientY;
    timelineHeightPx.value = Math.round(Math.min(maxH, Math.max(minH, startH + dy)));
  };
  const cleanup = () => {
    document.documentElement.classList.remove("nav-dragging");
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", cleanup);
    window.removeEventListener("pointercancel", cleanup);
    cleanupSplitDrag = null;
  };
  cleanupSplitDrag = cleanup;
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", cleanup);
  window.addEventListener("pointercancel", cleanup);
}

function onEditorKeyDown(ev: KeyboardEvent) {
  if (ev.key === "Escape" && colorPickerOpen.value) {
    ev.preventDefault();
    colorPickerOpen.value = false;
    return;
  }
  const tag = (ev.target as HTMLElement | null)?.tagName;
  const inInput = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
  if (ev.key === "Escape" && isFullPreview.value && !editingStageTextId.value) {
    ev.preventDefault();
    isFullPreview.value = false;
    return;
  }
  if (inInput) return;
  if ((ev.ctrlKey || ev.metaKey) && !ev.shiftKey && ev.key.toLowerCase() === "z") {
    ev.preventDefault();
    undoLastAction();
    return;
  }
  if (ev.code === "Space" && !ev.ctrlKey && !ev.metaKey && !ev.altKey) {
    ev.preventDefault();
    void togglePlay();
    return;
  }
  if ((ev.key === "Delete" || ev.key === "Backspace") && !editingStageTextId.value) {
    if (selectedOverlayId.value && overlays.value.some((o) => o.id === selectedOverlayId.value)) {
      ev.preventDefault();
      removeOverlay(selectedOverlayId.value);
    } else if (
      selectedVideoTrackId.value &&
      videoTracks.value.some((v) => v.id === selectedVideoTrackId.value)
    ) {
      ev.preventDefault();
      removeVideoTrack(selectedVideoTrackId.value);
    } else if (
      selectedAudioTrackId.value &&
      audioTracks.value.some((a) => a.id === selectedAudioTrackId.value)
    ) {
      ev.preventDefault();
      removeAudioTrack(selectedAudioTrackId.value);
    }
  }
}

function clampOverlayTiming(ov: VideoImageOverlay) {
  const start = Number.isFinite(ov.startSec) ? Math.max(0, ov.startSec) : 0;
  const end = Number.isFinite(ov.endSec) ? Math.max(start + 0.1, ov.endSec) : start + 0.5;
  ov.startSec = Number(start.toFixed(2));
  ov.endSec = Number(end.toFixed(2));
  collapseLeadGapIfNeeded();
}

function clampClipTiming(clip: VideoTrackClip | AudioTrackClip) {
  const trimIn = Number.isFinite(clip.trimInSec)
    ? Math.max(0, Math.min(Math.max(0, clip.sourceDurationSec - 0.1), clip.trimInSec))
    : 0;
  const maxDur = Math.max(0.1, clip.sourceDurationSec - trimIn);
  const start = Number.isFinite(clip.startSec) ? Math.max(0, clip.startSec) : 0;
  const end = Number.isFinite(clip.endSec)
    ? Math.max(start + 0.1, Math.min(start + maxDur, clip.endSec))
    : start + Math.min(maxDur, 1);
  clip.trimInSec = Number(trimIn.toFixed(2));
  clip.startSec = Number(start.toFixed(2));
  clip.endSec = Number(end.toFixed(2));
  collapseLeadGapIfNeeded();
}

function moveArrayItemById<T extends { id: string }>(arr: T[], fromId: string, toId: string): T[] {
  const fromIdx = arr.findIndex((x) => x.id === fromId);
  const toIdx = arr.findIndex((x) => x.id === toId);
  if (fromIdx < 0 || toIdx < 0 || fromIdx === toIdx) return arr;
  const next = arr.slice();
  const [moved] = next.splice(fromIdx, 1);
  next.splice(toIdx, 0, moved);
  return next;
}

function reorderOverlay(payload: { fromId: string; toId: string }) {
  pushUndoSnapshot();
  overlays.value = moveArrayItemById(overlays.value, payload.fromId, payload.toId);
}

function reorderVideoTrack(payload: { fromId: string; toId: string }) {
  pushUndoSnapshot();
  videoTracks.value = moveArrayItemById(videoTracks.value, payload.fromId, payload.toId);
}

const FONT_PRESETS = computed(() => [
  { key: "sans", label: t("editor.fontSans"), family: 'system-ui, "Microsoft YaHei", "PingFang SC", sans-serif' },
  { key: "yahei", label: t("editor.fontYahei"), family: '"Microsoft YaHei", "PingFang SC", "Hiragino Sans GB", sans-serif' },
  { key: "serif", label: t("editor.fontSerif"), family: 'SimSun, "Songti SC", Georgia, serif' },
  { key: "heiti", label: t("editor.fontHeiti"), family: 'SimHei, "Hiragino Sans GB", sans-serif' },
  { key: "kaiti", label: t("editor.fontKaiti"), family: 'KaiTi, "Kaiti SC", serif' },
  { key: "mono", label: t("editor.fontMono"), family: '"Cascadia Mono", "SF Mono", Consolas, Menlo, monospace' },
]);

const DEFAULT_TEXT_FONT = 'system-ui, "Microsoft YaHei", "PingFang SC", sans-serif';

const reversedOverlayEntries = computed(() =>
  overlays.value.map((ov, idx) => ({ ov, idx })).reverse()
);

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
const editingHeaderTitle = ref(false);
const editingHeaderTitleInput = ref("");
const headerTitleInputRef = ref<HTMLInputElement | null>(null);

function startEditHeaderTitle() {
  editingHeaderTitle.value = true;
  editingHeaderTitleInput.value =
    title.value || (isVideo.value ? t("editor.titleVideo") : t("editor.titleAudio"));
  void nextTick(() => {
    headerTitleInputRef.value?.focus();
    headerTitleInputRef.value?.select();
  });
}

function cancelEditHeaderTitle() {
  editingHeaderTitle.value = false;
  editingHeaderTitleInput.value = "";
}

function commitEditHeaderTitle() {
  if (!editingHeaderTitle.value) return;
  const fallbackLabel = isVideo.value ? t("editor.titleVideo") : t("editor.titleAudio");
  const next = editingHeaderTitleInput.value.trim();
  editingHeaderTitle.value = false;
  editingHeaderTitleInput.value = "";
  if (!title.value && next === fallbackLabel) return;
  title.value = next;
}
const format = ref<"mp4" | "gif" | "m4a" | "mp3" | "wav">("mp4");
const resolutionKey = ref<"native" | "4k" | "2k" | "1080p" | "720p" | "480p" | "360p">("native");
const targetFps = ref<number>(60);
const quality = ref<"high" | "medium" | "compact">("high");

const exporting = ref(false);
const exportProgress = ref(0);
const exportStage = ref("");
const exportedCount = ref(0);
const lastExportedSnapshot = ref<string | null>(null);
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

const hasMultiTrackOrAudioEdits = computed(
  () =>
    isMainClipEdited.value ||
    videoTracks.value.length > 0 ||
    audioTracks.value.length > 0 ||
    mainAudioDetached.value ||
    mainAudioMuted.value ||
    Math.abs(mainAudioVolume.value - 1) > 0.01
);

const canFastNativeSave = computed(() => {
  if (!draft.value) return false;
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

const isFromMediaLibrary = computed(() =>
  Boolean(draft.value?.sessionId?.startsWith("lib-"))
);

const currentExportSnapshot = computed(() =>
  JSON.stringify({
    format: format.value,
    resolutionKey: resolutionKey.value,
    targetFps: targetFps.value,
    quality: quality.value,
    durationSec: Number(durationSec.value.toFixed(2)),
    mainStartSec: Number(mainStartSec.value.toFixed(2)),
    mainEndSec: Number(mainEndSec.value.toFixed(2)),
    mainTrimInSec: Number(mainTrimInSec.value.toFixed(2)),
    mainAudioDetached: mainAudioDetached.value,
    mainAudioMuted: mainAudioMuted.value,
    mainAudioVolume: Number(mainAudioVolume.value.toFixed(2)),
    overlays: overlays.value,
    videoTracks: videoTracks.value,
    audioTracks: audioTracks.value,
  })
);

const exportDisabledReason = computed<string | null>(() => {
  if (exporting.value || !draft.value) return null;
  if (isFromMediaLibrary.value && canFastNativeSave.value) {
    return t("editor.noChangesHint");
  }
  if (
    lastExportedSnapshot.value !== null &&
    lastExportedSnapshot.value === currentExportSnapshot.value
  ) {
    return t("editor.alreadyExportedHint");
  }
  return null;
});

const trimmedDurationSec = computed(() => Math.max(0.1, durationSec.value));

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

// Lazily boost volume above 100% (up to 300%) via native Web Audio GainNode (0 KB deps).
let audioCtx: AudioContext | null = null;
const mediaGainNodes = new WeakMap<HTMLMediaElement, GainNode>();

function applyElementVolume(el: HTMLMediaElement, rawVol: number) {
  const vol = Math.min(3, Math.max(0, Number.isFinite(rawVol) ? rawVol : 1));
  const existingGain = mediaGainNodes.get(el);
  if (existingGain) {
    el.volume = 1;
    existingGain.gain.value = vol;
    if (audioCtx && audioCtx.state === "suspended" && !el.paused) {
      void audioCtx.resume().catch(() => {});
    }
    return;
  }
  if (vol <= 1) {
    el.volume = vol;
    return;
  }
  try {
    const AudioCtx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) {
      el.volume = Math.min(1, vol);
      return;
    }
    if (!audioCtx) {
      audioCtx = new AudioCtx();
    }
    const source = audioCtx.createMediaElementSource(el);
    const gain = audioCtx.createGain();
    gain.gain.value = vol;
    source.connect(gain);
    gain.connect(audioCtx.destination);
    mediaGainNodes.set(el, gain);
    el.volume = 1;
    if (audioCtx.state === "suspended") {
      void audioCtx.resume().catch(() => {});
    }
  } catch {
    el.volume = Math.min(1, vol);
  }
}

function applyMainAudioProps() {
  const el = getMediaEl();
  if (!el) return;
  el.muted = mainAudioMuted.value || mainAudioDetached.value;
  applyElementVolume(el, mainAudioVolume.value);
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
    applyElementVolume(el, vt.volume);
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
    applyElementVolume(el, at.volume);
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

let playOriginWallMs = 0;
let playOriginTimelineSec = 0;

function startSyncLoop() {
  if (syncRafId !== null) return;
  const tick = () => {
    const el = getMediaEl();
    if (!el || !isPlaying.value) {
      syncRafId = null;
      return;
    }

    let cur: number;
    if (!el.paused && isMainInRange(currentTimeSec.value)) {
      cur = Number((mainStartSec.value + (el.currentTime - mainTrimInSec.value)).toFixed(2));
      playOriginWallMs = performance.now();
      playOriginTimelineSec = cur;
    } else {
      cur = Number(
        (playOriginTimelineSec + (performance.now() - playOriginWallMs) / 1000).toFixed(2)
      );
    }

    if (cur >= durationSec.value) {
      isPlaying.value = false;
      el.pause();
      if (isMainInRange(0)) {
        el.currentTime = mainClipMediaTime(0);
      } else {
        el.currentTime = mainTrimInSec.value;
      }
      currentTimeSec.value = 0;
      pauseAllSubTracks();
      syncRafId = null;
      return;
    }

    if (isMainInRange(cur)) {
      if (el.paused) {
        const rel = mainClipMediaTime(cur);
        if (Math.abs(el.currentTime - rel) > 0.05) {
          try {
            el.currentTime = rel;
          } catch {
            // ignore before metadata loaded
          }
        }
        playOriginWallMs = performance.now();
        playOriginTimelineSec = cur;
        void el.play().catch(() => {});
      }
    } else if (!el.paused) {
      el.pause();
    }

    currentTimeSec.value = cur;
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
  const rounded = Number(dur.toFixed(2));
  const wasEdited = isMainClipEdited.value;
  sourceDurationSec.value = rounded;
  if (!wasEdited) {
    mainStartSec.value = 0;
    mainTrimInSec.value = 0;
    mainEndSec.value = rounded;
  }
  if (isVideo.value && videoRef.value && draft.value) {
    if (videoRef.value.videoWidth > 0 && videoRef.value.videoHeight > 0) {
      draft.value.width = videoRef.value.videoWidth;
      draft.value.height = videoRef.value.videoHeight;
      stageAspect.value = videoRef.value.videoWidth / videoRef.value.videoHeight;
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

function onMainPause() {
  if (isPlaying.value && !isMainInRange(currentTimeSec.value)) return;
  if (
    isPlaying.value &&
    currentTimeSec.value >= mainEndSec.value - 0.15 &&
    durationSec.value > mainEndSec.value + 0.05
  ) {
    return;
  }
  isPlaying.value = false;
}

function onMainEnded() {
  if (isPlaying.value && durationSec.value > mainEndSec.value + 0.05) {
    playOriginWallMs = performance.now();
    playOriginTimelineSec = mainEndSec.value;
    currentTimeSec.value = mainEndSec.value;
    return;
  }
  isPlaying.value = false;
  pauseAllSubTracks();
  stopSyncLoop();
}

function onTimeUpdate() {
  if (!isPlaying.value) return;
  const el = getMediaEl();
  if (!el) return;
  if (!isMainInRange(currentTimeSec.value)) return;
  const mapped = Number((mainStartSec.value + (el.currentTime - mainTrimInSec.value)).toFixed(2));
  if (isPlaying.value && mapped >= mainEndSec.value) {
    el.pause();
    currentTimeSec.value = mainEndSec.value;
    playOriginWallMs = performance.now();
    playOriginTimelineSec = mainEndSec.value;
    if (mainEndSec.value >= durationSec.value - 0.05) {
      isPlaying.value = false;
      currentTimeSec.value = 0;
      pauseAllSubTracks();
      stopSyncLoop();
    }
    return;
  }
  currentTimeSec.value = mapped;
  if (isPlaying.value && currentTimeSec.value >= durationSec.value) {
    isPlaying.value = false;
    el.pause();
    currentTimeSec.value = 0;
    pauseAllSubTracks();
    stopSyncLoop();
  }
}

async function togglePlay() {
  const el = getMediaEl();
  if (!el) return;
  if (!isPlaying.value) {
    if (audioCtx && audioCtx.state === "suspended") {
      void audioCtx.resume().catch(() => {});
    }
    applyMainAudioProps();
    if (currentTimeSec.value < 0 || currentTimeSec.value >= durationSec.value) {
      currentTimeSec.value = 0;
    }
    playOriginWallMs = performance.now();
    playOriginTimelineSec = currentTimeSec.value;
    if (isMainInRange(currentTimeSec.value)) {
      const rel = mainClipMediaTime(currentTimeSec.value);
      if (Math.abs(el.currentTime - rel) > 0.05) {
        el.currentTime = rel;
      }
      try {
        await el.play();
        mediaError.value = "";
        isPlaying.value = true;
        syncSubTracks(currentTimeSec.value, true);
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
      mediaError.value = "";
      isPlaying.value = true;
      syncSubTracks(currentTimeSec.value, true);
      startSyncLoop();
    }
  } else {
    isPlaying.value = false;
    el.pause();
    pauseAllSubTracks();
    stopSyncLoop();
  }
}

function seekTo(sec: number) {
  const clamped = Number(Math.min(Math.max(0.1, durationSec.value), Math.max(0, sec)).toFixed(2));
  currentTimeSec.value = clamped;
  playOriginWallMs = performance.now();
  playOriginTimelineSec = clamped;
  const el = getMediaEl();
  if (el) {
    if (isMainInRange(clamped)) {
      const rel = mainClipMediaTime(clamped);
      try {
        el.currentTime = rel;
      } catch {
        // ignore before metadata loaded
      }
      if (isPlaying.value && el.paused) {
        void el.play().catch(() => {});
      }
    } else {
      if (!el.paused) el.pause();
      if (clamped < mainStartSec.value) {
        try {
          el.currentTime = mainTrimInSec.value;
        } catch {
          // ignore
        }
      }
    }
  }
  syncSubTracks(clamped, isPlaying.value);
}

function handleUpdateMainClip(payload: {
  startSec: number;
  endSec: number;
  trimInSec: number;
}) {
  mainStartSec.value = payload.startSec;
  mainEndSec.value = payload.endSec;
  mainTrimInSec.value = payload.trimInSec;
}

function collapseLeadGapIfNeeded() {
  let minStart = mainStartSec.value;
  for (const ov of overlays.value) {
    if (ov.startSec < minStart) minStart = ov.startSec;
  }
  for (const vt of videoTracks.value) {
    if (vt.startSec < minStart) minStart = vt.startSec;
  }
  for (const at of audioTracks.value) {
    if (at.startSec < minStart) minStart = at.startSec;
  }
  if (minStart <= 0.01) return;
  const shift = Number(minStart.toFixed(2));
  mainStartSec.value = Number(Math.max(0, mainStartSec.value - shift).toFixed(2));
  mainEndSec.value = Number(Math.max(0.2, mainEndSec.value - shift).toFixed(2));
  for (const ov of overlays.value) {
    ov.startSec = Number(Math.max(0, ov.startSec - shift).toFixed(2));
    ov.endSec = Number(Math.max(ov.startSec + 0.1, ov.endSec - shift).toFixed(2));
  }
  for (const vt of videoTracks.value) {
    vt.startSec = Number(Math.max(0, vt.startSec - shift).toFixed(2));
    vt.endSec = Number(Math.max(vt.startSec + 0.1, vt.endSec - shift).toFixed(2));
  }
  for (const at of audioTracks.value) {
    at.startSec = Number(Math.max(0, at.startSec - shift).toFixed(2));
    at.endSec = Number(Math.max(at.startSec + 0.1, at.endSec - shift).toFixed(2));
  }
  seekTo(Math.max(0, currentTimeSec.value - shift));
}

function handleExtendTimeline(payload: {
  side: "left" | "right";
  sec: number;
  kind: "main" | "overlay" | "video" | "audio";
  clipId?: string;
  mode?: "move" | "left" | "right";
}) {
  if (payload.kind === "main") return;
  pushUndoSnapshot();
  const add = Math.max(0.1, Math.min(30, Number(payload.sec.toFixed(2))));
  const findTarget = () =>
    payload.kind === "overlay"
      ? overlays.value.find((x) => x.id === payload.clipId)
      : payload.kind === "video"
        ? videoTracks.value.find((x) => x.id === payload.clipId)
        : audioTracks.value.find((x) => x.id === payload.clipId);

  if (payload.side === "left") {
    // Unified rule: dragging any track (including Video 1 body or left edge) past 0s
    // shifts all other tracks right by +add to prepend black intro consistently.
    mainStartSec.value = Number((mainStartSec.value + add).toFixed(2));
    mainEndSec.value = Number((mainEndSec.value + add).toFixed(2));
    for (const ov of overlays.value) {
      if (payload.kind === "overlay" && ov.id === payload.clipId && payload.mode === "move") continue;
      ov.startSec = Number((ov.startSec + add).toFixed(2));
      ov.endSec = Number((ov.endSec + add).toFixed(2));
    }
    for (const vt of videoTracks.value) {
      if (payload.kind === "video" && vt.id === payload.clipId && payload.mode === "move") continue;
      vt.startSec = Number((vt.startSec + add).toFixed(2));
      vt.endSec = Number((vt.endSec + add).toFixed(2));
    }
    for (const at of audioTracks.value) {
      if (payload.kind === "audio" && at.id === payload.clipId && payload.mode === "move") continue;
      at.startSec = Number((at.startSec + add).toFixed(2));
      at.endSec = Number((at.endSec + add).toFixed(2));
    }
    if (payload.clipId) {
      const target = findTarget();
      if (target) {
        if (payload.mode === "move") {
          const len = Math.max(0.1, target.endSec - target.startSec);
          target.startSec = 0;
          target.endSec = Number(len.toFixed(2));
        } else if (payload.mode === "left") {
          const maxSpan =
            payload.kind === "overlay"
              ? Infinity
              : Math.max(
                  0.2,
                  (target as VideoTrackClip | AudioTrackClip).sourceDurationSec -
                    (target as VideoTrackClip | AudioTrackClip).trimInSec
                );
          target.startSec = Number(Math.max(0, target.endSec - maxSpan).toFixed(2));
        }
      }
    }
    seekTo(0);
  } else {
    if (payload.clipId) {
      const target = findTarget();
      if (target) {
        if (payload.mode === "move") {
          target.startSec = Number((target.startSec + add).toFixed(2));
          target.endSec = Number((target.endSec + add).toFixed(2));
        } else if (payload.mode === "right") {
          const maxSpan =
            payload.kind === "overlay"
              ? Infinity
              : Math.max(
                  0.2,
                  (target as VideoTrackClip | AudioTrackClip).sourceDurationSec -
                    (target as VideoTrackClip | AudioTrackClip).trimInSec
                );
          target.endSec = Number(Math.min(target.startSec + maxSpan, target.endSec + add).toFixed(2));
        }
      }
    }
    seekTo(currentTimeSec.value);
  }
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

    const maxDur = durationSec.value || 1;
    const start = Math.min(Math.max(0, maxDur - 0.2), Math.max(0, currentTimeSec.value));
    const safeStart = Math.max(0, start);
    const end = Math.min(maxDur, safeStart + 3);
    const id = `ov_${Date.now()}`;
    pushUndoSnapshot();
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

    const maxDur = durationSec.value || 1;
    const srcDur = probed.durationMs > 0 ? probed.durationMs / 1000 : Math.max(1, maxDur);
    const start = Math.max(0, Math.min(maxDur - 0.2, currentTimeSec.value));
    const end = Math.min(maxDur, start + srcDur);
    const id = `vt_${Date.now()}`;

    pushUndoSnapshot();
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

    const maxDur = durationSec.value || 1;
    const srcDur = probed.durationMs > 0 ? probed.durationMs / 1000 : Math.max(1, maxDur);
    const start = Math.max(0, Math.min(maxDur - 0.2, currentTimeSec.value));
    const end = Math.min(maxDur, start + srcDur);
    const id = `at_${Date.now()}`;

    pushUndoSnapshot();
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
  pushUndoSnapshot();
  mainAudioDetached.value = true;
  applyMainAudioProps();

  const id = `at_main_${Date.now()}`;
  audioTracks.value.push({
    id,
    sourcePath: draft.value.tempRelPath,
    title: t("timeline.detachedShort"),
    sourceDurationSec: Number(sourceDurationSec.value.toFixed(2)),
    trimInSec: Number(mainTrimInSec.value.toFixed(2)),
    startSec: Number(mainStartSec.value.toFixed(2)),
    endSec: Number(mainEndSec.value.toFixed(2)),
    volume: mainAudioVolume.value,
    muted: false,
  });
  selectedAudioTrackId.value = id;
  syncSubTracks(currentTimeSec.value, isPlaying.value);
  toast.success(t("editor.audioDetachedToast"));
}

function restoreMainVideoAudio() {
  pushUndoSnapshot();
  mainAudioDetached.value = false;
  const removedIds = new Set(
    audioTracks.value.filter((a) => a.id.startsWith("at_main_")).map((a) => a.id)
  );
  if (removedIds.size > 0) {
    audioTracks.value = audioTracks.value.filter((a) => !removedIds.has(a.id));
    if (selectedAudioTrackId.value && removedIds.has(selectedAudioTrackId.value)) {
      selectedAudioTrackId.value = null;
    }
  }
  applyMainAudioProps();
  syncSubTracks(currentTimeSec.value, isPlaying.value);
}

function detachVideoTrackAudio(videoTrackId: string) {
  const vt = videoTracks.value.find((v) => v.id === videoTrackId);
  if (!vt) return;
  if (!vt.hasAudio) {
    toast.warning(t("editor.noAudioStream"));
    return;
  }
  if (vt.audioDetached) return;
  pushUndoSnapshot();
  vt.audioDetached = true;

  const id = `at_vt_${videoTrackId}_${Date.now()}`;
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

function restoreVideoTrackAudio(videoTrackId: string) {
  const vt = videoTracks.value.find((v) => v.id === videoTrackId);
  if (!vt || !vt.audioDetached) return;
  pushUndoSnapshot();
  vt.audioDetached = false;
  const prefix = `at_vt_${videoTrackId}_`;
  const removedIds = new Set(
    audioTracks.value.filter((a) => a.id.startsWith(prefix)).map((a) => a.id)
  );
  if (removedIds.size > 0) {
    audioTracks.value = audioTracks.value.filter((a) => !removedIds.has(a.id));
    if (selectedAudioTrackId.value && removedIds.has(selectedAudioTrackId.value)) {
      selectedAudioTrackId.value = null;
    }
  }
  syncSubTracks(currentTimeSec.value, isPlaying.value);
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

function hexToRgba(hex: string | undefined, alpha: number): string {
  const clean = (hex || "#000000").replace("#", "").trim();
  const full =
    clean.length === 3
      ? clean
          .split("")
          .map((c) => c + c)
          .join("")
      : clean.padEnd(6, "0").slice(0, 6);
  const r = parseInt(full.slice(0, 2), 16) || 0;
  const g = parseInt(full.slice(2, 4), 16) || 0;
  const b = parseInt(full.slice(4, 6), 16) || 0;
  return `rgba(${r}, ${g}, ${b}, ${Math.min(1, Math.max(0, alpha))})`;
}

function getOverlayPreviewTextStyle(ov: VideoImageOverlay): Record<string, string> {
  const scale = Math.max(0.2, stageDisplayH.value / 720);
  const fontSize = Math.max(8, (ov.fontSize ?? 42) * scale);
  return {
    fontFamily: ov.fontFamily || DEFAULT_TEXT_FONT,
    fontSize: `${fontSize}px`,
    fontWeight: ov.fontWeight === "bold" ? "700" : "400",
    color: ov.color || "#ffffff",
    textAlign: ov.textAlign || "center",
    lineHeight: "1.3",
    padding: `${Math.round(10 * scale)}px ${Math.round(14 * scale)}px`,
    borderRadius: `${Math.round(8 * scale)}px`,
    backgroundColor: ov.bgEnabled
      ? hexToRgba(ov.bgColor || "#000000", ov.bgOpacity ?? 0.55)
      : "transparent",
  };
}

function renderSolidColorPngBase64(hex: string): string {
  const canvas = document.createElement("canvas");
  canvas.width = 64;
  canvas.height = 64;
  const ctx = canvas.getContext("2d");
  if (ctx) {
    ctx.fillStyle = hex || "#000000";
    ctx.fillRect(0, 0, 64, 64);
  }
  return canvas.toDataURL("image/png").replace(/^data:image\/png;base64,/, "");
}

function wrapCanvasText(
  ctx: CanvasRenderingContext2D,
  text: string,
  maxWidth: number
): string[] {
  const safeMax = Math.max(12, maxWidth);
  const lines: string[] = [];
  for (const para of (text || "").split(/\r?\n/)) {
    if (!para) {
      lines.push("");
      continue;
    }
    let current = "";
    for (const ch of para) {
      const candidate = current + ch;
      if (current && ctx.measureText(candidate).width > safeMax) {
        lines.push(current);
        current = ch;
      } else {
        current = candidate;
      }
    }
    lines.push(current);
  }
  return lines.length > 0 ? lines : [""];
}

function renderTextOverlayPngBase64(
  ov: VideoImageOverlay,
  outW: number,
  outH: number
): string {
  const w = Math.max(2, Math.round(ov.wRatio * outW));
  const h = Math.max(2, Math.round(ov.hRatio * outH));
  const scale = outH / 720;
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext("2d");
  if (!ctx) return "";

  const padX = Math.round(14 * scale);
  const padY = Math.round(10 * scale);
  const radius = Math.min(Math.round(8 * scale), w / 2, h / 2);

  if (ov.bgEnabled) {
    ctx.fillStyle = hexToRgba(ov.bgColor || "#000000", ov.bgOpacity ?? 0.55);
    ctx.beginPath();
    if (typeof ctx.roundRect === "function") {
      ctx.roundRect(0, 0, w, h, radius);
    } else {
      ctx.rect(0, 0, w, h);
    }
    ctx.fill();
  }

  const fontSize = Math.max(10, (ov.fontSize ?? 42) * scale);
  const weight = ov.fontWeight === "bold" ? "700" : "400";
  const family = ov.fontFamily || DEFAULT_TEXT_FONT;
  ctx.font = `${weight} ${fontSize}px ${family}`;
  ctx.fillStyle = ov.color || "#ffffff";
  ctx.textBaseline = "middle";

  const align = ov.textAlign || "center";
  ctx.textAlign = align;
  const maxTextW = Math.max(12, w - padX * 2);
  const lines = wrapCanvasText(ctx, ov.text || "", maxTextW);
  const lineH = fontSize * 1.3;
  const totalH = lines.length * lineH;
  const startY = (h - totalH) / 2 + lineH / 2;
  const anchorX = align === "left" ? padX : align === "right" ? w - padX : w / 2;

  for (let i = 0; i < lines.length; i++) {
    ctx.fillText(lines[i], anchorX, startY + i * lineH);
  }
  return canvas.toDataURL("image/png").replace(/^data:image\/png;base64,/, "");
}

async function materializeOverlaysForExport(): Promise<VideoImageOverlay[]> {
  if (!isVideo.value || overlays.value.length === 0) return [];
  const outW = Math.max(2, resolvedTargetDims.value.width || draft.value?.width || 1280);
  const outH = Math.max(2, resolvedTargetDims.value.height || draft.value?.height || 720);
  const result: VideoImageOverlay[] = [];

  for (const ov of overlays.value) {
    if (ov.kind === "color") {
      const b64 = renderSolidColorPngBase64(ov.color || "#000000");
      const rel = await api.stageOverlayPngBase64(b64);
      stagedOverlayPaths.add(rel);
      result.push({
        id: ov.id,
        imagePath: rel,
        xRatio: ov.xRatio,
        yRatio: ov.yRatio,
        wRatio: ov.wRatio,
        hRatio: ov.hRatio,
        startSec: ov.startSec,
        endSec: ov.endSec,
        opacity: ov.opacity,
      });
    } else if (ov.kind === "text") {
      const b64 = renderTextOverlayPngBase64(ov, outW, outH);
      const rel = await api.stageOverlayPngBase64(b64);
      stagedOverlayPaths.add(rel);
      result.push({
        id: ov.id,
        imagePath: rel,
        xRatio: ov.xRatio,
        yRatio: ov.yRatio,
        wRatio: ov.wRatio,
        hRatio: ov.hRatio,
        startSec: ov.startSec,
        endSec: ov.endSec,
        opacity: ov.opacity,
      });
    } else {
      result.push({
        id: ov.id,
        imagePath: ov.imagePath,
        xRatio: ov.xRatio,
        yRatio: ov.yRatio,
        wRatio: ov.wRatio,
        hRatio: ov.hRatio,
        startSec: ov.startSec,
        endSec: ov.endSec,
        opacity: ov.opacity,
      });
    }
  }
  return result;
}

function addColorOverlay(hex: string) {
  colorPickerOpen.value = false;
  pushUndoSnapshot();
  const start = Math.max(0, Math.min(Math.max(0, durationSec.value - 0.5), currentTimeSec.value));
  const end = Math.min(durationSec.value || 5, start + 3);
  const id = `ov_col_${Date.now()}_${Math.random().toString(36).slice(2, 5)}`;
  // Insert at the bottom of the overlay stack so existing images & text stay visible above it.
  overlays.value.unshift({
    id,
    imagePath: "",
    kind: "color",
    color: hex,
    xRatio: 0,
    yRatio: 0,
    wRatio: 1,
    hRatio: 1,
    startSec: Number(start.toFixed(2)),
    endSec: Number(Math.max(start + 0.5, end).toFixed(2)),
    opacity: 1,
  });
  selectedOverlayId.value = id;
}

function addTextOverlay() {
  colorPickerOpen.value = false;
  pushUndoSnapshot();
  const start = Math.max(0, Math.min(Math.max(0, durationSec.value - 0.5), currentTimeSec.value));
  const end = Math.min(durationSec.value || 5, start + 4);
  const id = `ov_txt_${Date.now()}_${Math.random().toString(36).slice(2, 5)}`;
  overlays.value.push({
    id,
    imagePath: "",
    kind: "text",
    text: t("editor.textDefault"),
    color: "#ffffff",
    fontFamily: DEFAULT_TEXT_FONT,
    fontSize: 42,
    fontWeight: "bold",
    textAlign: "center",
    bgEnabled: true,
    bgColor: "#000000",
    bgOpacity: 0.55,
    xRatio: 0.2,
    yRatio: 0.72,
    wRatio: 0.6,
    hRatio: 0.16,
    startSec: Number(start.toFixed(2)),
    endSec: Number(Math.max(start + 0.5, end).toFixed(2)),
    opacity: 1,
  });
  selectedOverlayId.value = id;
}

function moveOverlayLayer(id: string, dir: -1 | 1) {
  const idx = overlays.value.findIndex((o) => o.id === id);
  const nextIdx = idx + dir;
  if (idx < 0 || nextIdx < 0 || nextIdx >= overlays.value.length) return;
  pushUndoSnapshot();
  const next = overlays.value.slice();
  const [moved] = next.splice(idx, 1);
  next.splice(nextIdx, 0, moved);
  overlays.value = next;
}

function duplicateOverlay(id: string) {
  const idx = overlays.value.findIndex((o) => o.id === id);
  if (idx < 0) return;
  pushUndoSnapshot();
  const src = overlays.value[idx];
  const copyId = `ov_dup_${Date.now()}_${Math.random().toString(36).slice(2, 5)}`;
  const copy: VideoImageOverlay = {
    ...src,
    id: copyId,
    xRatio: src.kind === "color" ? src.xRatio : Math.min(0.95 - src.wRatio, src.xRatio + 0.03),
    yRatio: src.kind === "color" ? src.yRatio : Math.min(0.95 - src.hRatio, src.yRatio + 0.03),
  };
  const next = overlays.value.slice();
  next.splice(idx + 1, 0, copy);
  overlays.value = next;
  selectedOverlayId.value = copyId;
}

function removeOverlay(id: string) {
  pushUndoSnapshot();
  overlays.value = overlays.value.filter((o) => o.id !== id);
  if (selectedOverlayId.value === id) {
    selectedOverlayId.value = overlays.value[0]?.id ?? null;
  }
  collapseLeadGapIfNeeded();
}

function duplicateMainTrack() {
  if (!draft.value || !isVideo.value) return;
  pushUndoSnapshot();
  const copyId = `vt_dup_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
  videoTracks.value.push({
    id: copyId,
    sourcePath: draft.value.tempRelPath,
    title: title.value || t("timeline.mainTrack"),
    sourceDurationSec: Number(sourceDurationSec.value.toFixed(2)),
    trimInSec: Number(mainTrimInSec.value.toFixed(2)),
    startSec: Number(mainStartSec.value.toFixed(2)),
    endSec: Number(mainEndSec.value.toFixed(2)),
    xRatio: 0,
    yRatio: 0,
    wRatio: 1,
    hRatio: 1,
    opacity: 1,
    volume: mainAudioVolume.value,
    muted: mainAudioMuted.value,
    hasAudio: draft.value.hasAudio,
    audioDetached: mainAudioDetached.value,
  });
  selectedVideoTrackId.value = copyId;
  void nextTick(() => {
    syncSubTracks(currentTimeSec.value, isPlaying.value);
  });
}

function duplicateVideoTrack(id: string) {
  const src = videoTracks.value.find((v) => v.id === id);
  if (!src) return;
  pushUndoSnapshot();
  const copyId = `vt_dup_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
  videoTracks.value.push({
    ...src,
    id: copyId,
  });
  selectedVideoTrackId.value = copyId;
  void nextTick(() => {
    syncSubTracks(currentTimeSec.value, isPlaying.value);
  });
}

function removeVideoTrack(id: string) {
  pushUndoSnapshot();
  videoTrackEls.get(id)?.pause();
  videoTrackEls.delete(id);
  videoTracks.value = videoTracks.value.filter((v) => v.id !== id);
  if (selectedVideoTrackId.value === id) {
    selectedVideoTrackId.value = videoTracks.value[0]?.id ?? null;
  }
  collapseLeadGapIfNeeded();
}

function removeAudioTrack(id: string) {
  pushUndoSnapshot();
  audioTrackEls.get(id)?.pause();
  audioTrackEls.delete(id);
  audioTracks.value = audioTracks.value.filter((a) => a.id !== id);
  if (selectedAudioTrackId.value === id) {
    selectedAudioTrackId.value = audioTracks.value[0]?.id ?? null;
  }
  collapseLeadGapIfNeeded();
}

function duplicateAudioTrack(id: string) {
  const src = audioTracks.value.find((a) => a.id === id);
  if (!src) return;
  pushUndoSnapshot();
  const copyId = `at_dup_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
  audioTracks.value.push({
    ...src,
    id: copyId,
  });
  selectedAudioTrackId.value = copyId;
  void nextTick(() => {
    syncSubTracks(currentTimeSec.value, isPlaying.value);
  });
}

function toggleMuteAudioTrack(id: string) {
  const target = audioTracks.value.find((a) => a.id === id);
  if (!target) return;
  pushUndoSnapshot();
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
  pushUndoSnapshot();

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
    } else if (
      e.shiftKey ||
      (kind === "overlay" &&
        (box as VideoImageOverlay).kind &&
        (box as VideoImageOverlay).kind !== "image")
    ) {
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

async function handleSaveAs() {
  if (!draft.value || exporting.value) return;
  const ext = format.value;
  const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
  const baseName = (title.value.trim() || `mortisbox-${isVideo.value ? "video" : "audio"}-${stamp}`)
    .replace(/[\\/:*?"<>|]/g, "_")
    .replace(new RegExp(`\\.${ext}$`, "i"), "");
  const dest = await saveFileDialog({
    defaultPath: `${baseName}.${ext}`,
    filters: [
      {
        name: ext.toUpperCase(),
        extensions: [ext],
      },
    ],
  });
  if (!dest) return;

  exporting.value = true;
  exportProgress.value = 0;
  exportStage.value = canFastNativeSave.value
    ? t("editor.fastSavingStage")
    : t("editor.exportingStage");
  try {
    const materializedOverlays = await materializeOverlaysForExport();
    const rec = await api.exportRecordedMedia({
      sessionId: draft.value.sessionId,
      mode: draft.value.mode,
      tempRelPath: draft.value.tempRelPath,
      format: format.value,
      targetWidth: isVideo.value ? resolvedTargetDims.value.width : null,
      targetHeight: isVideo.value ? resolvedTargetDims.value.height : null,
      targetFps: isVideo.value ? targetFps.value : null,
      quality: quality.value,
      trimStartSec: 0,
      trimEndSec: durationSec.value,
      mainOffsetSec: mainStartSec.value,
      mainTrimInSec: mainTrimInSec.value,
      mainDurationSec: isMainClipEdited.value
        ? Number(Math.max(0.1, mainEndSec.value - mainStartSec.value).toFixed(2))
        : 0,
      overlays: materializedOverlays,
      videoTracks: isVideo.value ? videoTracks.value : [],
      audioTracks: audioTracks.value,
      mainAudioMuted: mainAudioMuted.value || mainAudioDetached.value,
      mainAudioVolume: mainAudioVolume.value,
      title: title.value.trim() || undefined,
      fastNativeSave: canFastNativeSave.value,
      destPath: dest,
    });
    toast.success(
      t("editor.exportedToast", { title: `${baseName}.${ext}`, size: formatBytes(rec.byteSize) })
    );
  } catch (err) {
    toast.error(t("editor.exportFailed", { err: String(err) }));
  } finally {
    exporting.value = false;
  }
}

async function handleExport() {
  if (!draft.value || exporting.value || exportDisabledReason.value) return;
  const exportSnapshot = currentExportSnapshot.value;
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
    const materializedOverlays = await materializeOverlaysForExport();
    const rec = await api.exportRecordedMedia({
      sessionId: draft.value.sessionId,
      mode: draft.value.mode,
      tempRelPath: draft.value.tempRelPath,
      format: format.value,
      targetWidth: isVideo.value ? resolvedTargetDims.value.width : null,
      targetHeight: isVideo.value ? resolvedTargetDims.value.height : null,
      targetFps: isVideo.value ? targetFps.value : null,
      quality: quality.value,
      trimStartSec: 0,
      trimEndSec: durationSec.value,
      mainOffsetSec: mainStartSec.value,
      mainTrimInSec: mainTrimInSec.value,
      mainDurationSec: isMainClipEdited.value
        ? Number(Math.max(0.1, mainEndSec.value - mainStartSec.value).toFixed(2))
        : 0,
      overlays: materializedOverlays,
      videoTracks: isVideo.value ? videoTracks.value : [],
      audioTracks: audioTracks.value,
      mainAudioMuted: mainAudioMuted.value || mainAudioDetached.value,
      mainAudioVolume: mainAudioVolume.value,
      title: title.value.trim() || undefined,
      fastNativeSave: didUnloadForFastSave,
      folderId: draft.value.targetFolderId ?? null,
    });
    exportedCount.value++;
    lastExportedSnapshot.value = exportSnapshot;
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

function closeColorPickerPopover() {
  colorPickerOpen.value = false;
}

watch(
  stageContainerRef,
  (el) => {
    stageResizeObserver?.disconnect();
    stageResizeObserver = null;
    if (!el || typeof ResizeObserver === "undefined") return;
    const update = () => {
      const style = window.getComputedStyle(el);
      const padX = (parseFloat(style.paddingLeft) || 0) + (parseFloat(style.paddingRight) || 0);
      const padY = (parseFloat(style.paddingTop) || 0) + (parseFloat(style.paddingBottom) || 0);
      stageBoxW.value = Math.max(0, el.clientWidth - padX);
      stageBoxH.value = Math.max(0, el.clientHeight - padY);
    };
    update();
    stageResizeObserver = new ResizeObserver(update);
    stageResizeObserver.observe(el);
  },
  { flush: "post" }
);

onMounted(async () => {
  window.addEventListener("pointerdown", closeColorPickerPopover);
  window.addEventListener("keydown", onEditorKeyDown);
  try {
    draft.value = await api.getRecordingDraft(props.sessionId);
    if (draft.value.title?.trim()) {
      title.value = draft.value.title.trim();
    }
    if (draft.value.tempRelPath.startsWith("ext/")) {
      externalMediaTokens.add(draft.value.tempRelPath);
    }
    if (draft.value.mode === "audio") {
      format.value = "m4a";
    } else {
      format.value = "mp4";
      targetFps.value = draft.value.fps || 60;
      if (draft.value.width > 0 && draft.value.height > 0) {
        stageAspect.value = draft.value.width / draft.value.height;
      }
    }
    const initDur = Math.max(0.5, Number((draft.value.durationMs / 1000).toFixed(2)));
    sourceDurationSec.value = initDur;
    mainStartSec.value = 0;
    mainTrimInSec.value = 0;
    mainEndSec.value = initDur;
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
  window.removeEventListener("pointerdown", closeColorPickerPopover);
  window.removeEventListener("keydown", onEditorKeyDown);
  cleanupSplitDrag?.();
  stageResizeObserver?.disconnect();
  stageResizeObserver = null;
  stopSyncLoop();
  pauseAllSubTracks();
  activeDragCleanup?.();
  unlistenProgress?.();
  unlistenResize?.();
  void releaseAllExternalTokens();
  void audioCtx?.close().catch(() => {});
  audioCtx = null;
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
      <div data-tauri-drag-region class="flex-1 flex items-center gap-2.5 min-w-0 mr-2">
        <template v-if="editingHeaderTitle">
          <AppIcon name="scissors" :size="16" class="text-[var(--accent)] shrink-0" />
          <input
            ref="headerTitleInputRef"
            v-model="editingHeaderTitleInput"
            type="text"
            class="flex-1 min-w-[90px] max-w-[260px] h-6 px-2 rounded bg-[var(--bg-elevated)] border border-[var(--accent)] outline-none text-[13.5px] font-semibold text-[var(--text-primary)]"
            @keydown.enter.stop.prevent="commitEditHeaderTitle"
            @keydown.esc.stop.prevent="cancelEditHeaderTitle"
            @blur="commitEditHeaderTitle"
          />
        </template>
        <button
          v-else
          type="button"
          class="flex items-center gap-2 h-6 min-w-0 text-left hover:opacity-85 cursor-pointer transition-opacity"
          :title="t('media.clickRename')"
          @click.stop="startEditHeaderTitle"
        >
          <AppIcon name="scissors" :size="16" class="text-[var(--accent)] shrink-0" />
          <span class="text-[14px] font-semibold truncate">
            {{ title || (isVideo ? t("editor.titleVideo") : t("editor.titleAudio")) }}
          </span>
        </button>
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
      <!-- Left: Preview stage + draggable splitter + multi-track timeline -->
      <div
        ref="leftPaneRef"
        class="flex-1 flex flex-col min-w-0 min-h-0"
        :class="isFullPreview ? 'p-0' : 'p-3'"
      >
        <!-- Video stage -->
        <div
          v-if="isVideo && draft"
          ref="stageContainerRef"
          class="group/stage flex-1 min-h-0 bg-black flex items-center justify-center overflow-hidden p-2 relative"
          :class="isFullPreview ? 'rounded-none border-0' : 'rounded-xl border border-[var(--border-subtle)]'"
        >
          <!-- Top-right quick full-window preview toggle -->
          <button
            type="button"
            class="absolute top-2.5 right-2.5 z-30 inline-flex items-center gap-1 px-2 py-1 rounded-md bg-black/55 hover:bg-black/80 text-white/90 text-[11px] backdrop-blur-sm cursor-pointer transition-opacity"
            :class="isFullPreview ? 'opacity-100' : 'opacity-0 group-hover/stage:opacity-100'"
            :title="isFullPreview ? t('editor.exitFullPreview') : t('editor.fullPreview')"
            @click.stop="isFullPreview = !isFullPreview"
          >
            <AppIcon :name="isFullPreview ? 'minimize' : 'maximize'" :size="12" />
            <span>{{ isFullPreview ? t("editor.exitFullPreview") : t("editor.fullPreview") }}</span>
          </button>

          <div
            ref="stageRef"
            class="relative shrink-0 bg-black"
            :style="fittedStageStyle"
          >
            <video
              :key="mediaReloadKey"
              ref="videoRef"
              :src="`${toMediaUrl(draft.tempRelPath)}?r=${mediaReloadKey}`"
              crossorigin="anonymous"
              preload="auto"
              playsinline
              class="w-full h-full block rounded"
              :class="mainMediaActiveNow ? 'opacity-100' : 'opacity-0'"
              @loadedmetadata="onLoadedMetadata"
              @timeupdate="onTimeUpdate"
              @play="isPlaying = true"
              @pause="onMainPause"
              @ended="onMainEnded"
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
                crossorigin="anonymous"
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

            <!-- Real-time overlay layers (solid color blocks, images, text layers — ordered bottom to top) -->
            <div
              v-for="ov in visibleOverlaysNow"
              :key="ov.id"
              class="absolute cursor-move border-2 transition-colors"
              :class="
                ov.kind === 'color'
                  ? selectedOverlayId === ov.id
                    ? 'border-violet-400 shadow-lg'
                    : 'border-violet-400/50 hover:border-violet-300'
                  : ov.kind === 'text'
                    ? selectedOverlayId === ov.id
                      ? 'border-rose-400 shadow-lg'
                      : 'border-rose-400/40 hover:border-rose-300'
                    : selectedOverlayId === ov.id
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
              @pointerdown="(e) => { if (editingStageTextId !== ov.id) startDragStageRect(ov, 'overlay', 'move', e); }"
              @dblclick.stop="startStageTextEdit(ov)"
            >
              <div
                v-if="ov.kind === 'color'"
                class="w-full h-full pointer-events-none"
                :style="{ backgroundColor: ov.color || '#000000' }"
              />
              <textarea
                v-else-if="ov.kind === 'text' && editingStageTextId === ov.id"
                :ref="(el) => setEditingStageTextRef(ov.id, el)"
                v-model="ov.text"
                class="w-full h-full resize-none outline-none border-0 overflow-hidden whitespace-pre-wrap break-words"
                :style="getOverlayPreviewTextStyle(ov)"
                @pointerdown.stop
                @dblclick.stop
                @keydown.esc.stop.prevent="finishStageTextEdit"
                @blur="finishStageTextEdit"
              />
              <div
                v-else-if="ov.kind === 'text'"
                class="w-full h-full flex flex-col justify-center overflow-hidden whitespace-pre-wrap break-words cursor-move"
                :style="getOverlayPreviewTextStyle(ov)"
                :title="t('editor.textDefault')"
              >
                {{ ov.text }}
              </div>
              <img
                v-else
                :src="ov.previewUrl || toMediaUrl(ov.imagePath)"
                draggable="false"
                class="w-full h-full object-contain pointer-events-none"
              />
              <div
                class="absolute -bottom-1.5 -right-1.5 w-3.5 h-3.5 rounded-sm cursor-nwse-resize"
                :class="
                  ov.kind === 'color'
                    ? 'bg-violet-400'
                    : ov.kind === 'text'
                      ? 'bg-rose-400'
                      : 'bg-amber-400'
                "
                :title="t('editor.resizeHint')"
                @pointerdown="(e) => startDragStageRect(ov, 'overlay', 'resize', e)"
              />
            </div>
          </div>

          <!-- Minimal floating transport bar in full-window preview mode -->
          <div
            v-if="isFullPreview"
            class="absolute inset-x-4 bottom-3 z-30 flex items-center gap-3 px-3 py-2 rounded-xl bg-black/65 backdrop-blur-md border border-white/12 text-white text-xs"
            @pointerdown.stop
          >
            <button
              type="button"
              class="w-7 h-7 rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] flex items-center justify-center cursor-pointer shrink-0"
              @click="togglePlay"
            >
              <AppIcon :name="isPlaying ? 'pause' : 'play'" :size="13" />
            </button>
            <span class="font-mono text-[11px] shrink-0">{{ formatDuration(currentTimeSec, true) }}</span>
            <input
              type="range"
              :min="0"
              :max="Math.max(0.1, durationSec)"
              step="0.05"
              :value="currentTimeSec"
              class="flex-1 accent-[var(--accent)] cursor-pointer"
              @input="(e) => seekTo(Number((e.target as HTMLInputElement).value))"
            />
            <span class="font-mono text-[11px] text-white/70 shrink-0">{{ formatDuration(durationSec, true) }}</span>
            <button
              type="button"
              class="p-1.5 rounded-lg hover:bg-white/15 cursor-pointer shrink-0"
              :title="t('editor.exitFullPreview')"
              @click="isFullPreview = false"
            >
              <AppIcon name="minimize" :size="13" />
            </button>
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
            crossorigin="anonymous"
            preload="auto"
            @loadedmetadata="onLoadedMetadata"
            @timeupdate="onTimeUpdate"
            @play="isPlaying = true"
            @pause="onMainPause"
            @ended="onMainEnded"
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
            crossorigin="anonymous"
            preload="metadata"
          />
        </div>

        <!-- Draggable horizontal splitter between preview stage and timeline -->
        <div
          v-show="!isFullPreview"
          class="h-2.5 shrink-0 flex items-center justify-center cursor-ns-resize group/split select-none"
          :title="t('editor.resizeSplitHint')"
          @pointerdown="startSplitDrag"
        >
          <div class="w-12 h-1 rounded-full bg-[var(--border-strong)] group-hover/split:bg-[var(--accent)] transition-colors" />
        </div>

        <!-- Transport + Multi-Track Timeline (single-row toolbar + scrollable tracks) -->
        <div
          v-show="!isFullPreview"
          class="panel-card p-2.5 flex flex-col gap-2 shrink-0 min-h-0 overflow-hidden"
          :style="{ height: `${timelineHeightPx}px` }"
        >
          <div class="shrink-0 flex items-center justify-between gap-1 flex-nowrap overflow-x-auto">
            <div class="flex items-center gap-1 shrink-0">
              <AppButton size="xs" variant="primary" class="!px-2" @click="togglePlay">
                <AppIcon :name="isPlaying ? 'pause' : 'play'" :size="12" />
                {{ isPlaying ? t("recorder.pause") : t("editor.playShort") }}
              </AppButton>
              <AppButton
                size="xs"
                variant="ghost"
                class="!px-2"
                :disabled="undoStack.length === 0"
                :title="t('editor.undoTitle')"
                @click="undoLastAction"
              >
                <AppIcon name="undo" :size="12" />
                {{ t("editor.undo") }}
              </AppButton>
            </div>

            <div class="flex items-center gap-1 shrink-0">
              <AppButton
                v-if="isVideo"
                size="xs"
                class="!px-2"
                :title="t('editor.addVideoTrack')"
                @click="addVideoTrack"
              >
                <AppIcon name="film" :size="12" /> {{ t("editor.addVideoShort") }}
              </AppButton>
              <AppButton
                v-if="isVideo"
                size="xs"
                class="!px-2"
                :title="t('editor.insertImage')"
                @click="addImageOverlay"
              >
                <AppIcon name="layers" :size="12" /> {{ t("editor.insertImageShort") }}
              </AppButton>
              <div v-if="isVideo" ref="colorPickerBtnRef" class="shrink-0" @pointerdown.stop>
                <AppButton size="xs" class="!px-2" @click="toggleColorPickerPopover">
                  <span class="w-2.5 h-2.5 rounded-sm border border-white/40 bg-gradient-to-br from-black to-white shrink-0" />
                  {{ t("editor.addColor") }}
                </AppButton>
                <Teleport to="body">
                  <div
                    v-if="colorPickerOpen"
                    class="fixed z-50 p-2 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-strong)] flex flex-col gap-1.5 min-w-[152px]"
                    style="box-shadow: var(--shadow-popover)"
                    :style="{ right: `${colorPickerPos.right}px`, bottom: `${colorPickerPos.bottom}px` }"
                    @pointerdown.stop
                  >
                    <button
                      type="button"
                      class="flex items-center gap-2 px-2 py-1 rounded hover:bg-[var(--bg-hover)] text-[12px] text-[var(--text-primary)] cursor-pointer"
                      @click="addColorOverlay('#000000')"
                    >
                      <span class="w-3.5 h-3.5 rounded-sm bg-black border border-white/25 shrink-0" />
                      <span>{{ t("editor.colorBlack") }}</span>
                    </button>
                    <button
                      type="button"
                      class="flex items-center gap-2 px-2 py-1 rounded hover:bg-[var(--bg-hover)] text-[12px] text-[var(--text-primary)] cursor-pointer"
                      @click="addColorOverlay('#ffffff')"
                    >
                      <span class="w-3.5 h-3.5 rounded-sm bg-white border border-black/20 shrink-0" />
                      <span>{{ t("editor.colorWhite") }}</span>
                    </button>
                    <div class="my-0.5 border-t border-[var(--border-subtle)]" />
                    <div class="flex items-center gap-1.5 px-1">
                      <input
                        v-model="customColorHex"
                        type="color"
                        class="w-7 h-6 rounded border border-[var(--border-subtle)] bg-transparent cursor-pointer shrink-0"
                      />
                      <AppButton
                        size="xs"
                        variant="primary"
                        class="flex-1 !py-0.5 !text-[11.5px]"
                        @click="addColorOverlay(customColorHex)"
                      >
                        {{ t("editor.add") }}
                      </AppButton>
                    </div>
                  </div>
                </Teleport>
              </div>
              <AppButton v-if="isVideo" size="xs" class="!px-2" @click="addTextOverlay">
                <span class="text-[12px] font-serif font-bold leading-none">T</span>
                {{ t("editor.addText") }}
              </AppButton>
              <AppButton
                size="xs"
                class="!px-2"
                :title="t('editor.addAudioTrack')"
                @click="addAudioTrack"
              >
                <AppIcon name="music" :size="12" /> {{ t("editor.addAudioShort") }}
              </AppButton>
            </div>
          </div>

          <TrimTimeline
            :duration-sec="durationSec"
            :current-time-sec="currentTimeSec"
            :main-start-sec="mainStartSec"
            :main-end-sec="mainEndSec"
            :main-trim-in-sec="mainTrimInSec"
            :source-duration-sec="sourceDurationSec"
            :main-title="title || (isVideo ? t('editor.titleVideo') : t('editor.titleAudio'))"
            :is-video="isVideo"
            :main-has-audio="draft?.hasAudio"
            :main-audio-detached="mainAudioDetached"
            :overlays="isVideo ? overlays : []"
            :selected-overlay-id="selectedOverlayId"
            :video-tracks="isVideo ? videoTracks : []"
            :selected-video-track-id="selectedVideoTrackId"
            :audio-tracks="audioTracks"
            :selected-audio-track-id="selectedAudioTrackId"
            @drag-start="pushUndoSnapshot"
            @drag-end="collapseLeadGapIfNeeded"
            @seek="seekTo"
            @update-main-clip="handleUpdateMainClip"
            @extend-timeline="handleExtendTimeline"
            @select-overlay="selectedOverlayId = $event"
            @update-overlay-time="handleUpdateOverlayTime"
            @move-overlay-layer="(p) => moveOverlayLayer(p.id, p.dir)"
            @reorder-overlay="reorderOverlay"
            @duplicate-overlay="duplicateOverlay"
            @remove-overlay="removeOverlay"
            @select-video-track="selectedVideoTrackId = $event"
            @update-video-track-time="handleUpdateVideoTrackTime"
            @reorder-video-track="reorderVideoTrack"
            @detach-video-track-audio="detachVideoTrackAudio"
            @restore-video-track-audio="restoreVideoTrackAudio"
            @duplicate-video-track="duplicateVideoTrack"
            @remove-video-track="removeVideoTrack"
            @select-audio-track="selectedAudioTrackId = $event"
            @update-audio-track-time="handleUpdateAudioTrackTime"
            @toggle-mute-audio-track="toggleMuteAudioTrack"
            @duplicate-audio-track="duplicateAudioTrack"
            @remove-audio-track="removeAudioTrack"
            @detach-main-audio="detachMainVideoAudio"
            @restore-main-audio="restoreMainVideoAudio"
            @duplicate-main-track="duplicateMainTrack"
          />
        </div>
      </div>

      <!-- Right sidebar: Track Inspectors + Export parameters -->
      <aside
        v-show="!isFullPreview"
        class="w-80 shrink-0 border-l border-[var(--border-subtle)] bg-[var(--bg-sidebar)] p-3.5 overflow-y-auto flex flex-col gap-3"
      >
        <!-- Main Track Audio Control (quick detach/mute/volume) -->
        <div v-if="draft && draft.hasAudio" class="elevated-card p-2.5 space-y-1.5 text-[11px]">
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
              @click="
                pushUndoSnapshot();
                mainAudioMuted = !mainAudioMuted;
              "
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
                max="3"
                step="0.05"
                class="w-20 accent-[var(--accent)]"
                @pointerdown="pushUndoSnapshot"
              />
            </div>
          </div>
          <div v-else class="text-[10.5px] text-amber-400/90">
            {{ t("editor.audioDetachedBadge") }}
          </div>
        </div>

        <!-- Video Tracks Inspector -->
        <div v-if="isVideo && videoTracks.length > 0" class="elevated-card p-2.5 space-y-2">
          <div class="text-xs font-semibold text-[var(--clip-sky-text)]">
            {{ t("editor.videoTracks", { n: videoTracks.length }) }}
          </div>
          <div class="space-y-1.5">
            <div
              v-for="(vt, idx) in videoTracks"
              :key="vt.id"
              class="p-2 rounded border text-[11px] space-y-1.5 cursor-pointer"
              :class="
                selectedVideoTrackId === vt.id
                  ? 'border-sky-500/70 bg-sky-500/10'
                  : 'border-[var(--border-subtle)] bg-[var(--bg-surface)]'
              "
              @click="
                selectedVideoTrackId = vt.id;
                seekTo(vt.startSec);
              "
            >
              <div class="flex items-center justify-between gap-2">
                <span class="font-medium text-[var(--clip-sky-text)] truncate">
                  #{{ idx + 2 }} {{ vt.title }}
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
                    v-else-if="vt.hasAudio && vt.audioDetached"
                    type="button"
                    class="text-amber-400 hover:underline cursor-pointer"
                    @click.stop="restoreVideoTrackAudio(vt.id)"
                  >
                    {{ t("editor.restoreAudio") }}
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
                    class="no-spin w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                    @focus="pushUndoSnapshot"
                    @change="clampClipTiming(vt)"
                  />
                </label>
                <label class="space-y-0.5">
                  <span class="text-[10px] text-[var(--text-muted)]">{{ t("editor.endSec") }}</span>
                  <input
                    v-model.number="vt.endSec"
                    type="number"
                    step="0.1"
                    :min="vt.startSec"
                    :max="Math.max(vt.startSec + 0.1, vt.startSec + vt.sourceDurationSec - vt.trimInSec)"
                    class="no-spin w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                    @focus="pushUndoSnapshot"
                    @change="clampClipTiming(vt)"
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
                    class="no-spin w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                    @focus="pushUndoSnapshot"
                    @change="clampClipTiming(vt)"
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
                  @pointerdown="pushUndoSnapshot"
                />
              </label>
              <div
                v-if="vt.hasAudio && !vt.audioDetached"
                class="flex items-center justify-between gap-2 text-[10px] text-[var(--text-muted)]"
              >
                <button
                  type="button"
                  class="px-1.5 py-0.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] cursor-pointer"
                  @click.stop="
                    pushUndoSnapshot();
                    vt.muted = !vt.muted;
                  "
                >
                  {{ vt.muted ? t("editor.unmuteTrack") : t("editor.muteTrack") }}
                </button>
                <div class="flex items-center gap-1.5">
                  <span>{{ t("editor.volume", { pct: Math.round(vt.volume * 100) }) }}</span>
                  <input
                    v-model.number="vt.volume"
                    type="range"
                    min="0"
                    max="3"
                    step="0.05"
                    class="w-20 accent-sky-400"
                    @pointerdown="pushUndoSnapshot"
                  />
                </div>
              </div>
            </div>
          </div>
        </div>

        <!-- Audio Tracks Inspector -->
        <div v-if="audioTracks.length > 0" class="elevated-card p-2.5 space-y-2">
          <div class="text-xs font-semibold text-[var(--clip-emerald-text)]">
            {{ t("editor.audioTracks", { n: audioTracks.length }) }}
          </div>
          <div class="space-y-1.5">
            <div
              v-for="(at, idx) in audioTracks"
              :key="at.id"
              class="p-2 rounded border text-[11px] space-y-1.5 cursor-pointer"
              :class="
                selectedAudioTrackId === at.id
                  ? 'border-emerald-500/70 bg-emerald-500/10'
                  : 'border-[var(--border-subtle)] bg-[var(--bg-surface)]'
              "
              @click="
                selectedAudioTrackId = at.id;
                seekTo(at.startSec);
              "
            >
              <div class="flex items-center justify-between gap-2">
                <span class="font-medium text-[var(--clip-emerald-text)] truncate">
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
                    class="no-spin w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                    @focus="pushUndoSnapshot"
                    @change="clampClipTiming(at)"
                  />
                </label>
                <label class="space-y-0.5">
                  <span class="text-[10px] text-[var(--text-muted)]">{{ t("editor.endSec") }}</span>
                  <input
                    v-model.number="at.endSec"
                    type="number"
                    step="0.1"
                    :min="at.startSec"
                    :max="Math.max(at.startSec + 0.1, at.startSec + at.sourceDurationSec - at.trimInSec)"
                    class="no-spin w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                    @focus="pushUndoSnapshot"
                    @change="clampClipTiming(at)"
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
                    class="no-spin w-full h-6 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono"
                    @focus="pushUndoSnapshot"
                    @change="clampClipTiming(at)"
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
                    max="3"
                    step="0.05"
                    class="w-20 accent-emerald-400"
                    @pointerdown="pushUndoSnapshot"
                  />
                </div>
              </div>
            </div>
          </div>
        </div>

        <!-- Overlay Layers Inspector (Solid Color / Image / Text — listed top-to-bottom visually) -->
        <div v-if="isVideo && overlays.length > 0" class="elevated-card p-2.5 space-y-2">
          <div class="flex items-center justify-between text-xs font-semibold text-[var(--text-primary)]">
            <span>{{ t("editor.overlayTrackList", { n: overlays.length }) }}</span>
          </div>

          <div class="space-y-1.5">
            <div
              v-for="entry in reversedOverlayEntries"
              :key="entry.ov.id"
              class="p-2 rounded border text-[11px] space-y-1.5 cursor-pointer"
              :class="
                entry.ov.kind === 'color'
                  ? selectedOverlayId === entry.ov.id
                    ? 'border-violet-400/70 bg-violet-500/10'
                    : 'border-[var(--border-subtle)] bg-[var(--bg-surface)]'
                  : entry.ov.kind === 'text'
                    ? selectedOverlayId === entry.ov.id
                      ? 'border-rose-400/70 bg-rose-500/10'
                      : 'border-[var(--border-subtle)] bg-[var(--bg-surface)]'
                    : selectedOverlayId === entry.ov.id
                      ? 'border-amber-400/70 bg-amber-500/10'
                      : 'border-[var(--border-subtle)] bg-[var(--bg-surface)]'
              "
              @click="
                selectedOverlayId = entry.ov.id;
                seekTo(entry.ov.startSec);
              "
            >
              <div class="flex items-center justify-between gap-1.5">
                <span
                  class="font-medium truncate"
                  :class="
                    entry.ov.kind === 'color'
                      ? 'text-[var(--clip-violet-text)]'
                      : entry.ov.kind === 'text'
                        ? 'text-[var(--clip-rose-text)]'
                        : 'text-[var(--clip-amber-text)]'
                  "
                >
                  {{
                    entry.ov.kind === "color"
                      ? t("editor.colorIndex", { n: entry.idx + 1 })
                      : entry.ov.kind === "text"
                        ? t("editor.textIndex", { n: entry.idx + 1 })
                        : t("editor.imageIndex", { n: entry.idx + 1 })
                  }}
                </span>
                <div class="flex items-center gap-1 shrink-0">
                  <button
                    type="button"
                    :disabled="entry.idx >= overlays.length - 1"
                    class="px-1 rounded hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] cursor-pointer disabled:opacity-30 disabled:cursor-not-allowed"
                    :title="t('editor.layerUp')"
                    @click.stop="moveOverlayLayer(entry.ov.id, 1)"
                  >
                    ↑
                  </button>
                  <button
                    type="button"
                    :disabled="entry.idx <= 0"
                    class="px-1 rounded hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] cursor-pointer disabled:opacity-30 disabled:cursor-not-allowed"
                    :title="t('editor.layerDown')"
                    @click.stop="moveOverlayLayer(entry.ov.id, -1)"
                  >
                    ↓
                  </button>
                  <button
                    type="button"
                    class="p-0.5 rounded hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] cursor-pointer"
                    :title="t('timeline.clipContextDuplicate')"
                    @click.stop="duplicateOverlay(entry.ov.id)"
                  >
                    <AppIcon name="copy" :size="11" />
                  </button>
                  <button
                    type="button"
                    class="text-[var(--danger)] hover:underline cursor-pointer ml-0.5"
                    @click.stop="removeOverlay(entry.ov.id)"
                  >
                    {{ t("editor.remove") }}
                  </button>
                </div>
              </div>

              <!-- Solid color controls -->
              <div v-if="entry.ov.kind === 'color'" class="flex items-center justify-between gap-2">
                <div class="flex items-center gap-1">
                  <button
                    type="button"
                    class="px-1.5 py-0.5 rounded border text-[10px] cursor-pointer"
                    :class="
                      entry.ov.color === '#000000'
                        ? 'border-[var(--accent)] bg-[var(--accent-soft)]'
                        : 'border-[var(--border-subtle)] bg-[var(--bg-elevated)]'
                    "
                    @click.stop="entry.ov.color = '#000000'"
                  >
                    {{ t("editor.colorBlack") }}
                  </button>
                  <button
                    type="button"
                    class="px-1.5 py-0.5 rounded border text-[10px] cursor-pointer"
                    :class="
                      entry.ov.color === '#ffffff'
                        ? 'border-[var(--accent)] bg-[var(--accent-soft)]'
                        : 'border-[var(--border-subtle)] bg-[var(--bg-elevated)]'
                    "
                    @click.stop="entry.ov.color = '#ffffff'"
                  >
                    {{ t("editor.colorWhite") }}
                  </button>
                </div>
                <label class="flex items-center gap-1 text-[10px] font-mono text-[var(--text-muted)]">
                  <input
                    v-model="entry.ov.color"
                    type="color"
                    class="w-6 h-5 rounded border border-[var(--border-subtle)] bg-transparent cursor-pointer"
                    @click.stop
                  />
                  <span>{{ entry.ov.color }}</span>
                </label>
              </div>

              <!-- Compact text layer controls -->
              <div v-else-if="entry.ov.kind === 'text'" class="space-y-1">
                <textarea
                  v-model="entry.ov.text"
                  rows="1"
                  :placeholder="t('editor.textPlaceholder')"
                  class="w-full px-2 py-1 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)] text-[11.5px] leading-snug resize-y"
                  @focus="pushUndoSnapshot"
                  @click.stop
                />
                <div class="flex items-center gap-1">
                  <select
                    v-model="entry.ov.fontFamily"
                    :title="t('editor.fontLabel')"
                    class="flex-1 min-w-0 h-6 px-1 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[10.5px]"
                    @pointerdown="pushUndoSnapshot"
                    @click.stop
                  >
                    <option v-for="fp in FONT_PRESETS" :key="fp.key" :value="fp.family">
                      {{ fp.label }}
                    </option>
                  </select>
                  <input
                    v-model.number="entry.ov.fontSize"
                    type="number"
                    min="12"
                    max="160"
                    step="2"
                    :title="t('editor.fontSizeLabel')"
                    class="w-12 h-6 px-1 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[10.5px] shrink-0"
                    @focus="pushUndoSnapshot"
                    @click.stop
                  />
                  <input
                    v-model="entry.ov.color"
                    type="color"
                    class="w-6 h-6 rounded border border-[var(--border-subtle)] bg-transparent cursor-pointer shrink-0"
                    @pointerdown="pushUndoSnapshot"
                    @click.stop
                  />
                  <button
                    type="button"
                    class="w-6 h-6 rounded border text-[10.5px] font-bold cursor-pointer shrink-0"
                    :class="
                      entry.ov.fontWeight === 'bold'
                        ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]'
                        : 'border-[var(--border-subtle)] bg-[var(--bg-elevated)] text-[var(--text-secondary)]'
                    "
                    :title="t('editor.fontBold')"
                    @click.stop="
                      pushUndoSnapshot();
                      entry.ov.fontWeight = entry.ov.fontWeight === 'bold' ? 'normal' : 'bold';
                    "
                  >
                    B
                  </button>
                </div>
                <div class="flex items-center gap-1.5 text-[10px]">
                  <div class="flex rounded border border-[var(--border-subtle)] overflow-hidden shrink-0">
                    <button
                      v-for="al in [
                        { k: 'left', l: t('editor.alignLeft') },
                        { k: 'center', l: t('editor.alignCenter') },
                        { k: 'right', l: t('editor.alignRight') },
                      ]"
                      :key="al.k"
                      type="button"
                      class="px-1.5 h-5 cursor-pointer"
                      :class="
                        (entry.ov.textAlign || 'center') === al.k
                          ? 'bg-[var(--accent)] text-white'
                          : 'bg-[var(--bg-elevated)] text-[var(--text-secondary)]'
                      "
                      @click.stop="
                        pushUndoSnapshot();
                        entry.ov.textAlign = al.k as 'left' | 'center' | 'right';
                      "
                    >
                      {{ al.l }}
                    </button>
                  </div>
                  <label class="inline-flex items-center gap-1 cursor-pointer text-[var(--text-secondary)] shrink-0">
                    <input
                      v-model="entry.ov.bgEnabled"
                      type="checkbox"
                      class="accent-[var(--accent)]"
                      @change="pushUndoSnapshot"
                      @click.stop
                    />
                    <span>{{ t("editor.bgShort") }}</span>
                  </label>
                  <template v-if="entry.ov.bgEnabled">
                    <input
                      v-model="entry.ov.bgColor"
                      type="color"
                      class="w-5 h-5 rounded border border-[var(--border-subtle)] bg-transparent cursor-pointer shrink-0"
                      @pointerdown="pushUndoSnapshot"
                      @click.stop
                    />
                    <input
                      v-model.number="entry.ov.bgOpacity"
                      type="range"
                      min="0.1"
                      max="1"
                      step="0.05"
                      class="flex-1 min-w-0 accent-rose-400"
                      @pointerdown="pushUndoSnapshot"
                      @click.stop
                    />
                  </template>
                </div>
              </div>

              <!-- Compact single-row timing + opacity -->
              <div class="flex items-center gap-1 text-[10px] text-[var(--text-muted)]">
                <span class="shrink-0">{{ t("editor.startShort") }}</span>
                <input
                  v-model.number="entry.ov.startSec"
                  type="number"
                  step="0.1"
                  min="0"
                  class="no-spin w-14 h-5 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[var(--text-primary)]"
                  @focus="pushUndoSnapshot"
                  @change="clampOverlayTiming(entry.ov)"
                  @click.stop
                />
                <span class="shrink-0">{{ t("editor.endShort") }}</span>
                <input
                  v-model.number="entry.ov.endSec"
                  type="number"
                  step="0.1"
                  :min="entry.ov.startSec"
                  class="no-spin w-14 h-5 px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[var(--text-primary)]"
                  @focus="pushUndoSnapshot"
                  @change="clampOverlayTiming(entry.ov)"
                  @click.stop
                />
                <span class="shrink-0 ml-0.5">{{ t("editor.opacityShort") }}</span>
                <input
                  v-model.number="entry.ov.opacity"
                  type="range"
                  min="0.1"
                  max="1"
                  step="0.05"
                  class="flex-1 min-w-0"
                  :class="
                    entry.ov.kind === 'color'
                      ? 'accent-violet-400'
                      : entry.ov.kind === 'text'
                        ? 'accent-rose-400'
                        : 'accent-amber-400'
                  "
                  :title="t('editor.opacity', { pct: Math.round(entry.ov.opacity * 100) })"
                  @pointerdown="pushUndoSnapshot"
                  @click.stop
                />
              </div>
            </div>
          </div>
        </div>

        <!-- Export Settings -->
        <div class="space-y-2.5 text-[13px]">
          <h4 class="text-[14.5px] font-semibold">{{ t("editor.exportSettings") }}</h4>

          <label class="block space-y-1">
            <span class="text-[12px] text-[var(--text-muted)]">{{ t("editor.saveName") }}</span>
            <input
              v-model="title"
              type="text"
              :placeholder="t('editor.saveNamePlaceholder')"
              class="w-full h-8 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)]"
            />
          </label>

          <label class="block space-y-1">
            <span class="text-[12px] text-[var(--text-muted)]">{{ t("editor.exportFormat") }}</span>
            <select
              v-model="format"
              class="w-full h-8 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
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
                class="w-full h-8 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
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
                class="w-full h-8 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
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
              class="w-full h-8 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
            >
              <option value="high">{{ t("editor.qualityHigh") }}</option>
              <option value="medium">{{ t("editor.qualityMedium") }}</option>
              <option value="compact">{{ t("editor.qualityCompact") }}</option>
            </select>
          </label>

          <div
            v-if="gifTooHeavyWarning"
            class="p-2 rounded bg-amber-500/15 border border-amber-500/35 text-[11px] text-[var(--clip-amber-text)]"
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

          <div class="grid grid-cols-10 gap-2">
            <AppButton
              size="md"
              class="col-span-3 !px-2 !bg-white !text-zinc-900 !border !border-[var(--border-strong)] hover:!bg-zinc-100"
              :disabled="exporting || !draft"
              @click="handleSaveAs"
            >
              {{ t("lightbox.saveAs") }}
            </AppButton>
            <AppButton
              variant="primary"
              size="md"
              class="col-span-7 !px-2"
              :disabled="exporting || Boolean(exportDisabledReason)"
              :title="exportDisabledReason ?? undefined"
              @click="handleExport"
            >
              <AppIcon name="download" :size="14" />
              {{
                canFastNativeSave
                  ? t("editor.fastSaveBtn")
                  : t("editor.exportBtn", { fmt: format.toUpperCase() })
              }}
            </AppButton>
          </div>
        </div>
      </aside>
    </div>
  </div>
</template>
