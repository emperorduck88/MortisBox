<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { toMediaUrl } from "@/api/tauri";
import { useI18n } from "@/i18n";
import { formatDuration } from "@/utils/format";
import type {
  AudioTrackClip,
  VideoImageOverlay,
  VideoTrackClip,
} from "@/types/models";

const props = defineProps<{
  durationSec: number;
  currentTimeSec: number;
  mainStartSec: number;
  mainEndSec: number;
  mainTrimInSec: number;
  sourceDurationSec: number;
  mainTitle?: string;
  isVideo?: boolean;
  mainHasAudio?: boolean;
  mainAudioDetached?: boolean;
  overlays?: VideoImageOverlay[];
  selectedOverlayId?: string | null;
  videoTracks?: VideoTrackClip[];
  selectedVideoTrackId?: string | null;
  audioTracks?: AudioTrackClip[];
  selectedAudioTrackId?: string | null;
}>();

const emit = defineEmits<{
  updateMainClip: [payload: { startSec: number; endSec: number; trimInSec: number }];
  dragStart: [];
  dragEnd: [];
  seek: [sec: number];
  extendTimeline: [
    payload: {
      side: "left" | "right";
      sec: number;
      kind: "main" | "overlay" | "video" | "audio";
      clipId?: string;
      mode?: "move" | "left" | "right";
    }
  ];
  selectOverlay: [id: string];
  updateOverlayTime: [payload: { id: string; startSec: number; endSec: number }];
  moveOverlayLayer: [payload: { id: string; dir: -1 | 1 }];
  reorderOverlay: [payload: { fromId: string; toId: string }];
  duplicateOverlay: [id: string];
  removeOverlay: [id: string];
  selectVideoTrack: [id: string];
  updateVideoTrackTime: [payload: { id: string; startSec: number; endSec: number }];
  reorderVideoTrack: [payload: { fromId: string; toId: string }];
  detachVideoTrackAudio: [id: string];
  restoreVideoTrackAudio: [id: string];
  duplicateVideoTrack: [id: string];
  removeVideoTrack: [id: string];
  selectAudioTrack: [id: string];
  updateAudioTrackTime: [payload: { id: string; startSec: number; endSec: number }];
  toggleMuteAudioTrack: [id: string];
  duplicateAudioTrack: [id: string];
  removeAudioTrack: [id: string];
  detachMainAudio: [];
  restoreMainAudio: [];
  duplicateMainTrack: [];
}>();

const { t } = useI18n();
const trackRef = ref<HTMLDivElement | null>(null);
const hScrollRef = ref<HTMLDivElement | null>(null);
const timelineZoom = ref(1);
const dragging = ref<"playhead" | "main" | "clip" | null>(null);
const dragFrozenDuration = ref<number | null>(null);
const liveDragMaxEnd = ref<number | null>(null);
const snapEnabled = ref(true);
const snapLineSec = ref<number | null>(null);
let cleanupActiveDrag: (() => void) | null = null;

interface ContextMenuState {
  x: number;
  y: number;
  target:
    | { kind: "main" }
    | { kind: "video"; id: string; hasAudio: boolean; detached: boolean }
    | { kind: "audio"; id: string; muted: boolean }
    | { kind: "overlay"; id: string; canUp: boolean; canDown: boolean };
}
const ctxMenu = ref<ContextMenuState | null>(null);

const reversedOverlays = computed(() =>
  (props.overlays || []).map((ov, idx) => ({ ov, idx })).reverse()
);

const reversedVideoTracks = computed(() =>
  (props.videoTracks || []).map((vt, idx) => ({ vt, idx })).reverse()
);

// Vertical track drag reorder state (same-group only: overlay<->overlay, video<->video)
const trackReorderDrag = ref<{
  group: "overlay" | "video";
  fromId: string;
  overId: string | null;
  pos: "before" | "after";
} | null>(null);
let cleanupTrackReorder: (() => void) | null = null;

function beginTrackReorder(group: "overlay" | "video", id: string, ev: PointerEvent) {
  if (ev.button !== 0) return;
  const listLen = group === "overlay" ? (props.overlays?.length ?? 0) : (props.videoTracks?.length ?? 0);
  if (listLen <= 1) return;
  cleanupTrackReorder?.();
  const startY = ev.clientY;
  let active = false;

  const onMove = (e: PointerEvent) => {
    if (!active) {
      if (Math.abs(e.clientY - startY) < 5) return;
      active = true;
      closeContextMenu();
      document.documentElement.classList.add("nav-dragging");
      trackReorderDrag.value = { group, fromId: id, overId: null, pos: "before" };
    }
    const el = document.elementFromPoint(e.clientX, e.clientY) as HTMLElement | null;
    const row = el?.closest(`[data-track-group="${group}"]`) as HTMLElement | null;
    const targetId = row?.dataset.trackId ?? null;
    if (!row || !targetId || targetId === id) {
      if (trackReorderDrag.value) trackReorderDrag.value.overId = null;
      return;
    }
    const rect = row.getBoundingClientRect();
    const pos = e.clientY < rect.top + rect.height / 2 ? "before" : "after";
    trackReorderDrag.value = { group, fromId: id, overId: targetId, pos };
  };

  const finish = () => {
    const state = trackReorderDrag.value;
    trackReorderDrag.value = null;
    document.documentElement.classList.remove("nav-dragging");
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", finish);
    window.removeEventListener("pointercancel", finish);
    cleanupTrackReorder = null;
    if (active && state && state.overId && state.overId !== state.fromId) {
      if (state.group === "overlay") {
        emit("reorderOverlay", { fromId: state.fromId, toId: state.overId });
      } else {
        emit("reorderVideoTrack", { fromId: state.fromId, toId: state.overId });
      }
    }
  };

  cleanupTrackReorder = () => {
    trackReorderDrag.value = null;
    document.documentElement.classList.remove("nav-dragging");
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", finish);
    window.removeEventListener("pointercancel", finish);
    cleanupTrackReorder = null;
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", finish);
  window.addEventListener("pointercancel", finish);
}

const safeDuration = computed(() =>
  Math.max(0.5, liveDragMaxEnd.value ?? dragFrozenDuration.value ?? props.durationSec)
);
const snapLinePct = computed(() =>
  snapLineSec.value === null
    ? null
    : Math.min(100, Math.max(0, (snapLineSec.value / safeDuration.value) * 100))
);

function collectSnapTargets(
  excludeKind: "main" | "overlay" | "video" | "audio",
  excludeId?: string
): number[] {
  const targets: number[] = [0, dragFrozenDuration.value ?? props.durationSec];
  if (excludeKind !== "main") {
    targets.push(props.mainStartSec, props.mainEndSec);
  }
  for (const ov of props.overlays || []) {
    if (excludeKind === "overlay" && ov.id === excludeId) continue;
    targets.push(ov.startSec, ov.endSec);
  }
  for (const vt of props.videoTracks || []) {
    if (excludeKind === "video" && vt.id === excludeId) continue;
    targets.push(vt.startSec, vt.endSec);
  }
  for (const at of props.audioTracks || []) {
    if (excludeKind === "audio" && at.id === excludeId) continue;
    targets.push(at.startSec, at.endSec);
  }
  return targets;
}

function snapPoint(
  val: number,
  targets: number[],
  tol: number
): { val: number; line: number | null } {
  if (!snapEnabled.value || tol <= 0) return { val, line: null };
  let bestTarget: number | null = null;
  let bestDist = tol;
  for (const tgt of targets) {
    const d = Math.abs(val - tgt);
    if (d <= bestDist) {
      bestDist = d;
      bestTarget = tgt;
    }
  }
  return bestTarget !== null ? { val: bestTarget, line: bestTarget } : { val, line: null };
}

function snapRange(
  start: number,
  end: number,
  targets: number[],
  tol: number
): { start: number; end: number; line: number | null } {
  if (!snapEnabled.value || tol <= 0) return { start, end, line: null };
  const len = end - start;
  let bestDist = tol;
  let bestLine: number | null = null;
  let bestStart = start;
  for (const tgt of targets) {
    const ds = Math.abs(start - tgt);
    if (ds <= bestDist) {
      bestDist = ds;
      bestLine = tgt;
      bestStart = tgt;
    }
    const de = Math.abs(end - tgt);
    if (de <= bestDist && tgt - len >= 0) {
      bestDist = de;
      bestLine = tgt;
      bestStart = tgt - len;
    }
  }
  return { start: bestStart, end: bestStart + len, line: bestLine };
}
const mainStartPct = computed(() =>
  Math.min(100, Math.max(0, (props.mainStartSec / safeDuration.value) * 100))
);
const mainWidthPct = computed(() =>
  Math.max(
    2,
    Math.min(
      100 - mainStartPct.value,
      ((Math.max(props.mainStartSec + 0.1, props.mainEndSec) - props.mainStartSec) /
        safeDuration.value) *
        100
    )
  )
);
const playPct = computed(() =>
  Math.min(100, Math.max(0, (props.currentTimeSec / safeDuration.value) * 100))
);
const extendHint = ref<{ side: "left" | "right"; sec: number } | null>(null);

function formatTickLabel(sec: number): string {
  const m = Math.floor(sec / 60);
  const s = sec - m * 60;
  const sStr = Number.isInteger(s)
    ? String(s).padStart(2, "0")
    : s.toFixed(1).padStart(4, "0");
  return `${String(m).padStart(2, "0")}:${sStr}`;
}

function adjustTimelineZoom(factor: number, anchorClientX?: number) {
  const oldZoom = timelineZoom.value;
  const nextZoom = Math.min(12, Math.max(1, Number((oldZoom * factor).toFixed(2))));
  if (nextZoom === oldZoom) return;
  const scroller = hScrollRef.value;
  if (scroller) {
    const rect = scroller.getBoundingClientRect();
    const cursorX =
      anchorClientX !== undefined
        ? Math.max(0, Math.min(rect.width, anchorClientX - rect.left))
        : rect.width / 2;
    const contentX = scroller.scrollLeft + cursorX;
    const ratio = scroller.scrollWidth > 0 ? contentX / scroller.scrollWidth : 0;
    timelineZoom.value = nextZoom;
    void nextTick(() => {
      scroller.scrollLeft = Math.max(0, ratio * scroller.scrollWidth - cursorX);
    });
  } else {
    timelineZoom.value = nextZoom;
  }
}

function resetTimelineZoom() {
  timelineZoom.value = 1;
  if (hScrollRef.value) {
    hScrollRef.value.scrollLeft = 0;
  }
}

function onTimelineWheel(ev: WheelEvent) {
  if (ev.ctrlKey || ev.metaKey) {
    ev.preventDefault();
    const factor = ev.deltaY < 0 ? 1.2 : 1 / 1.2;
    adjustTimelineZoom(factor, ev.clientX);
    return;
  }
  if (ev.shiftKey && hScrollRef.value && timelineZoom.value > 1) {
    ev.preventDefault();
    hScrollRef.value.scrollLeft += ev.deltaY;
  }
}

const rulerTicks = computed(() => {
  const dur = safeDuration.value;
  const targetTicks = Math.min(80, Math.max(6, Math.round(6 * timelineZoom.value)));
  const rawStep = dur / targetTicks;
  const candidates = [0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120];
  const step = candidates.find((c) => c >= rawStep) ?? 120;
  const ticks: { sec: number; pct: number; label: string; align: "left" | "center" | "right" }[] = [];
  for (let s = 0; s <= dur + 0.001; s += step) {
    const sec = Number(Math.min(dur, s).toFixed(1));
    const pct = (sec / dur) * 100;
    ticks.push({
      sec,
      pct,
      label: formatTickLabel(sec),
      align: pct < 3 ? "left" : pct > 97 ? "right" : "center",
    });
  }
  return ticks;
});

function roundTime(val: number): number {
  return Number(Math.max(0, Math.min(safeDuration.value, val)).toFixed(2));
}

function clientXToRawSec(clientX: number, el?: HTMLElement | null): number {
  const target = el ?? trackRef.value;
  if (!target) return 0;
  const rect = target.getBoundingClientRect();
  if (rect.width <= 0) return 0;
  return ((clientX - rect.left) / rect.width) * safeDuration.value;
}

function clientXToSec(clientX: number, el?: HTMLElement | null): number {
  const raw = clientXToRawSec(clientX, el);
  return Number(Math.min(safeDuration.value, Math.max(0, raw)).toFixed(2));
}

const SEEK_THROTTLE_MS = 10;
let seekThrottleTimer: number | null = null;
let lastSeekEmitAt = 0;
let pendingSeekSec: number | null = null;

function clearThrottledSeek() {
  if (seekThrottleTimer !== null) {
    window.clearTimeout(seekThrottleTimer);
    seekThrottleTimer = null;
  }
  pendingSeekSec = null;
}

function emitSeekThrottled(sec: number) {
  const now = performance.now();
  const elapsed = now - lastSeekEmitAt;
  if (elapsed >= SEEK_THROTTLE_MS) {
    clearThrottledSeek();
    lastSeekEmitAt = now;
    emit("seek", sec);
    return;
  }
  pendingSeekSec = sec;
  if (seekThrottleTimer === null) {
    seekThrottleTimer = window.setTimeout(() => {
      seekThrottleTimer = null;
      if (pendingSeekSec !== null) {
        const next = pendingSeekSec;
        pendingSeekSec = null;
        lastSeekEmitAt = performance.now();
        emit("seek", next);
      }
    }, SEEK_THROTTLE_MS - elapsed);
  }
}

function flushThrottledSeek() {
  if (seekThrottleTimer !== null) {
    window.clearTimeout(seekThrottleTimer);
    seekThrottleTimer = null;
  }
  if (pendingSeekSec !== null) {
    const next = pendingSeekSec;
    pendingSeekSec = null;
    lastSeekEmitAt = performance.now();
    emit("seek", next);
  }
}

function beginPlayheadDrag(ev: PointerEvent) {
  if (ev.button !== 0) return;
  ctxMenu.value = null;
  ev.preventDefault();
  cleanupActiveDrag?.();
  lastSeekEmitAt = 0;
  const targetEl = (ev.currentTarget as HTMLElement | null) ?? trackRef.value;
  dragging.value = "playhead";
  const onMove = (e: PointerEvent) => {
    emitSeekThrottled(clientXToSec(e.clientX, targetEl));
  };
  const finish = () => {
    flushThrottledSeek();
    dragging.value = null;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", finish);
    window.removeEventListener("pointercancel", finish);
    cleanupActiveDrag = null;
  };
  cleanupActiveDrag = () => {
    clearThrottledSeek();
    dragging.value = null;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", finish);
    window.removeEventListener("pointercancel", finish);
    cleanupActiveDrag = null;
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", finish);
  window.addEventListener("pointercancel", finish);
  onMove(ev);
}

function beginMainClipDrag(mode: "move" | "left" | "right", ev: PointerEvent) {
  if (ev.button !== 0) return;
  ctxMenu.value = null;
  ev.preventDefault();
  ev.stopPropagation();
  cleanupActiveDrag?.();
  emit("dragStart");

  const trackEl = trackRef.value;
  if (!trackEl) return;
  const rect = trackEl.getBoundingClientRect();
  if (rect.width <= 0) return;

  const frozenDur = Math.max(0.5, props.durationSec);
  dragFrozenDuration.value = frozenDur;
  dragging.value = "main";
  extendHint.value = null;

  const originClientX = ev.clientX;
  const origStart = props.mainStartSec;
  const origEnd = Math.max(origStart + 0.2, props.mainEndSec);
  const origTrimIn = Math.max(0, props.mainTrimInSec);
  const srcDur = Math.max(0.2, props.sourceDurationSec);
  const segLen = Math.max(0.2, origEnd - origStart);
  const minSeg = 0.2;

  const snapTargets = collectSnapTargets("main");
  let curStart = origStart;
  let curEnd = origEnd;
  let curTrimIn = origTrimIn;
  let restoredEndOnUp: number | null = null;

  const onMove = (e: PointerEvent) => {
    const deltaSec = ((e.clientX - originClientX) / rect.width) * frozenDur;
    const snapTol = (4 / rect.width) * safeDuration.value;
    extendHint.value = null;
    if (mode === "move") {
      const maxStart = Math.max(0, frozenDur - segLen);
      const rawStart = Math.min(maxStart, Math.max(0, origStart + deltaSec));
      const snapped = snapRange(rawStart, rawStart + segLen, snapTargets, snapTol);
      curStart = Number(Math.min(maxStart, Math.max(0, snapped.start)).toFixed(2));
      curEnd = Number(Math.min(frozenDur, curStart + segLen).toFixed(2));
      snapLineSec.value = snapped.line;
      restoredEndOnUp = null;
      emit("updateMainClip", { startSec: curStart, endSec: curEnd, trimInSec: origTrimIn });
      emitSeekThrottled(curStart);
    } else if (mode === "left") {
      // Pure trim/restore bounded by the physical source media (no black padding on edge drag)
      const clampedTrimIn = Math.max(
        0,
        Math.min(origTrimIn + (segLen - minSeg), origTrimIn + deltaSec)
      );
      const actualDelta = clampedTrimIn - origTrimIn;
      const desiredStart = origStart + actualDelta;
      curTrimIn = Number(clampedTrimIn.toFixed(2));
      if (desiredStart >= 0) {
        const sn = snapPoint(desiredStart, snapTargets, snapTol);
        const snappedTrim = Math.max(
          0,
          Math.min(origTrimIn + (segLen - minSeg), origTrimIn + (sn.val - origStart))
        );
        const snappedStart = origStart + (snappedTrim - origTrimIn);
        curStart = Number(Math.max(0, snappedStart).toFixed(2));
        curTrimIn = Number(snappedTrim.toFixed(2));
        curEnd = origEnd;
        snapLineSec.value = Math.abs(snappedStart - sn.val) < 0.02 ? sn.line : null;
        restoredEndOnUp = null;
      } else {
        curStart = 0;
        const targetEnd = Number(
          Math.min(srcDur - curTrimIn, origEnd + Math.abs(desiredStart)).toFixed(2)
        );
        curEnd = Number(Math.min(frozenDur, targetEnd).toFixed(2));
        snapLineSec.value = null;
        restoredEndOnUp = targetEnd > frozenDur + 0.01 ? targetEnd : null;
      }
      emit("updateMainClip", { startSec: curStart, endSec: curEnd, trimInSec: curTrimIn });
      emitSeekThrottled(curStart);
    } else {
      // Pure trim/restore bounded by remaining source duration
      const maxEnd = origStart + Math.max(minSeg, srcDur - origTrimIn);
      const clampedRaw = Math.max(origStart + minSeg, Math.min(maxEnd, origEnd + deltaSec));
      const sn = snapPoint(clampedRaw, snapTargets, snapTol);
      const rawEnd = Math.max(origStart + minSeg, Math.min(maxEnd, sn.val));
      curStart = origStart;
      curEnd = Number(Math.min(frozenDur, rawEnd).toFixed(2));
      curTrimIn = origTrimIn;
      snapLineSec.value = Math.abs(rawEnd - sn.val) < 0.02 ? sn.line : null;
      restoredEndOnUp = rawEnd > frozenDur + 0.01 ? Number(rawEnd.toFixed(2)) : null;
      emit("updateMainClip", { startSec: curStart, endSec: curEnd, trimInSec: curTrimIn });
      emitSeekThrottled(curEnd);
    }
  };

  const onUp = () => {
    extendHint.value = null;
    snapLineSec.value = null;
    liveDragMaxEnd.value = null;
    dragFrozenDuration.value = null;
    dragging.value = null;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onUp);
    cleanupActiveDrag = null;

    if (restoredEndOnUp !== null) {
      emit("updateMainClip", { startSec: curStart, endSec: restoredEndOnUp, trimInSec: curTrimIn });
    }

    // Jianying-style convenience: when trimming the head of a main clip that sat flush at 0s,
    // snap it back to 0s if no other clip starts inside [0, curStart), avoiding unwanted black intro.
    if (mode === "left" && origStart <= 0.01 && curStart > 0.05) {
      const hasEarlierClip =
        (props.overlays || []).some((o) => o.startSec < curStart - 0.05) ||
        (props.videoTracks || []).some((v) => v.startSec < curStart - 0.05) ||
        (props.audioTracks || []).some((a) => a.startSec < curStart - 0.05);
      if (!hasEarlierClip) {
        clearThrottledSeek();
        const nextLen = Number(Math.max(minSeg, curEnd - curStart).toFixed(2));
        emit("updateMainClip", { startSec: 0, endSec: nextLen, trimInSec: curTrimIn });
        emit("seek", 0);
        emit("dragEnd");
        return;
      }
    }
    flushThrottledSeek();
    emit("dragEnd");
  };

  cleanupActiveDrag = () => {
    clearThrottledSeek();
    extendHint.value = null;
    snapLineSec.value = null;
    liveDragMaxEnd.value = null;
    dragFrozenDuration.value = null;
    dragging.value = null;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onUp);
    cleanupActiveDrag = null;
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  window.addEventListener("pointercancel", onUp);
}

function beginClipDrag(
  laneKind: "overlay" | "video" | "audio",
  clip: { id: string; startSec: number; endSec: number; maxDurSec?: number },
  mode: "move" | "left" | "right",
  ev: PointerEvent
) {
  if (ev.button !== 0) return;
  ctxMenu.value = null;
  ev.preventDefault();
  ev.stopPropagation();
  cleanupActiveDrag?.();
  emit("dragStart");

  if (laneKind === "overlay") emit("selectOverlay", clip.id);
  else if (laneKind === "video") emit("selectVideoTrack", clip.id);
  else emit("selectAudioTrack", clip.id);

  const trackEl = trackRef.value;
  if (!trackEl) return;
  const rect = trackEl.getBoundingClientRect();
  if (rect.width <= 0) return;

  const frozenDur = Math.max(0.5, props.durationSec);
  dragFrozenDuration.value = frozenDur;
  liveDragMaxEnd.value = null;
  snapLineSec.value = null;
  dragging.value = "clip";
  extendHint.value = null;
  const originClientX = ev.clientX;
  const originClientY = ev.clientY;
  let lastClientX = ev.clientX;
  const origStart = clip.startSec;
  const origEnd = Math.max(clip.startSec + 0.1, clip.endSec);
  const segLen = Math.max(0.1, origEnd - origStart);
  const minSeg = 0.1;
  const maxSpan =
    clip.maxDurSec && clip.maxDurSec > 0 ? clip.maxDurSec : Infinity;
  const snapTargets = collectSnapTargets(laneKind, clip.id);
  const canReorder =
    mode === "move" &&
    (laneKind === "overlay" || laneKind === "video") &&
    ((laneKind === "overlay"
      ? props.overlays?.length ?? 0
      : props.videoTracks?.length ?? 0) > 1);

  if (props.currentTimeSec < origStart || props.currentTimeSec > origEnd) {
    emit("seek", origStart);
  }

  const emitTime = (startSec: number, endSec: number) => {
    const payload = { id: clip.id, startSec, endSec };
    if (laneKind === "overlay") emit("updateOverlayTime", payload);
    else if (laneKind === "video") emit("updateVideoTrackTime", payload);
    else emit("updateAudioTrackTime", payload);
  };

  const onMove = (e: PointerEvent) => {
    lastClientX = e.clientX;

    // Allow dragging the right-side clip bar vertically to reorder layers in the same group
    if (canReorder && (laneKind === "overlay" || laneKind === "video")) {
      if (Math.abs(e.clientY - originClientY) >= 10 || trackReorderDrag.value?.fromId === clip.id) {
        const hit = document.elementFromPoint(e.clientX, e.clientY) as HTMLElement | null;
        const row = hit?.closest(`[data-track-group="${laneKind}"]`) as HTMLElement | null;
        const targetId = row?.dataset.trackId ?? null;
        if (row && targetId && targetId !== clip.id) {
          const rowRect = row.getBoundingClientRect();
          const pos = e.clientY < rowRect.top + rowRect.height / 2 ? "before" : "after";
          document.documentElement.classList.add("nav-dragging");
          trackReorderDrag.value = { group: laneKind, fromId: clip.id, overId: targetId, pos };
          extendHint.value = null;
          return;
        }
        if (trackReorderDrag.value?.fromId === clip.id) {
          trackReorderDrag.value = null;
          document.documentElement.classList.remove("nav-dragging");
        }
      }
    }

    const deltaSec = ((e.clientX - originClientX) / rect.width) * frozenDur;
    const snapTol = (4 / rect.width) * safeDuration.value;
    let nextStart = origStart;
    let nextEnd = origEnd;

    if (mode === "move") {
      const rawStart = origStart + deltaSec;
      if (rawStart < -0.05) {
        extendHint.value = {
          side: "left",
          sec: Math.min(30, Math.max(0.1, Number(Math.abs(rawStart).toFixed(1)))),
        };
        liveDragMaxEnd.value = null;
        snapLineSec.value = null;
        nextStart = 0;
        nextEnd = Number(Math.min(frozenDur, segLen).toFixed(2));
      } else {
        extendHint.value = null;
        const clampedStart = Math.max(0, rawStart);
        const snapped = snapRange(clampedStart, clampedStart + segLen, snapTargets, snapTol);
        nextStart = Number(Math.max(0, snapped.start).toFixed(2));
        nextEnd = Number((nextStart + segLen).toFixed(2));
        snapLineSec.value = snapped.line;
        // Expand visual timeline smoothly to the right so full-length clips can be dragged past Video 1
        liveDragMaxEnd.value = Math.max(frozenDur, nextEnd);
      }
      emitSeekThrottled(nextStart);
    } else if (mode === "left") {
      const rawStart = Math.max(origEnd - maxSpan, origStart + deltaSec);
      if (laneKind === "overlay" && rawStart < -0.05) {
        extendHint.value = {
          side: "left",
          sec: Math.min(30, Math.max(0.1, Number(Math.abs(rawStart).toFixed(1)))),
        };
        snapLineSec.value = null;
        nextStart = 0;
      } else {
        extendHint.value = null;
        const clamped = Math.min(origEnd - minSeg, Math.max(0, rawStart));
        const sn = snapPoint(clamped, snapTargets, snapTol);
        nextStart = Number(Math.min(origEnd - minSeg, Math.max(origEnd - maxSpan, Math.max(0, sn.val))).toFixed(2));
        snapLineSec.value = Math.abs(nextStart - sn.val) < 0.02 ? sn.line : null;
      }
      liveDragMaxEnd.value = null;
      emitSeekThrottled(nextStart);
    } else {
      extendHint.value = null;
      const rawEnd = Math.max(origStart + minSeg, Math.min(origStart + maxSpan, origEnd + deltaSec));
      const sn = snapPoint(rawEnd, snapTargets, snapTol);
      nextEnd = Number(Math.max(origStart + minSeg, Math.min(origStart + maxSpan, sn.val)).toFixed(2));
      snapLineSec.value = Math.abs(nextEnd - sn.val) < 0.02 ? sn.line : null;
      liveDragMaxEnd.value = Math.max(frozenDur, nextEnd);
      emitSeekThrottled(nextEnd);
    }

    emitTime(nextStart, nextEnd);
  };

  const onUp = () => {
    const reorderState =
      trackReorderDrag.value?.fromId === clip.id ? trackReorderDrag.value : null;
    const pendingExtend = extendHint.value;
    trackReorderDrag.value = null;
    extendHint.value = null;
    snapLineSec.value = null;
    liveDragMaxEnd.value = null;
    dragFrozenDuration.value = null;
    document.documentElement.classList.remove("nav-dragging");
    dragging.value = null;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onUp);
    cleanupActiveDrag = null;

    if (reorderState && reorderState.overId && reorderState.overId !== clip.id) {
      clearThrottledSeek();
      // Preserve original timestamps when the gesture was predominantly vertical reordering
      if (Math.abs(lastClientX - originClientX) < 18) {
        emitTime(origStart, origEnd);
      }
      if (reorderState.group === "overlay") {
        emit("reorderOverlay", { fromId: clip.id, toId: reorderState.overId });
      } else {
        emit("reorderVideoTrack", { fromId: clip.id, toId: reorderState.overId });
      }
      return;
    }

    if (pendingExtend) {
      clearThrottledSeek();
      emit("extendTimeline", {
        side: pendingExtend.side,
        sec: pendingExtend.sec,
        kind: laneKind,
        clipId: clip.id,
        mode,
      });
      return;
    }
    flushThrottledSeek();
    emit("dragEnd");
  };

  cleanupActiveDrag = () => {
    clearThrottledSeek();
    if (trackReorderDrag.value?.fromId === clip.id) {
      trackReorderDrag.value = null;
    }
    extendHint.value = null;
    snapLineSec.value = null;
    liveDragMaxEnd.value = null;
    dragFrozenDuration.value = null;
    document.documentElement.classList.remove("nav-dragging");
    dragging.value = null;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onUp);
    cleanupActiveDrag = null;
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  window.addEventListener("pointercancel", onUp);
}

function onLaneSeek(ev: PointerEvent) {
  if (ev.button !== 0) return;
  ctxMenu.value = null;
  ev.preventDefault();
  const sec = clientXToSec(ev.clientX, ev.currentTarget as HTMLElement | null);
  emit("seek", sec);
}

function openMainContextMenu(ev: MouseEvent) {
  if (!props.isVideo) return;
  ev.preventDefault();
  ev.stopPropagation();
  ctxMenu.value = {
    x: Math.min(ev.clientX, Math.max(8, window.innerWidth - 180)),
    y: Math.min(ev.clientY, Math.max(8, window.innerHeight - 90)),
    target: { kind: "main" },
  };
}

function openVideoClipContextMenu(vt: VideoTrackClip, ev: MouseEvent) {
  ev.preventDefault();
  ev.stopPropagation();
  emit("selectVideoTrack", vt.id);
  ctxMenu.value = {
    x: Math.min(ev.clientX, Math.max(8, window.innerWidth - 180)),
    y: Math.min(ev.clientY, Math.max(8, window.innerHeight - 100)),
    target: { kind: "video", id: vt.id, hasAudio: vt.hasAudio, detached: vt.audioDetached },
  };
}

function openAudioClipContextMenu(at: AudioTrackClip, ev: MouseEvent) {
  ev.preventDefault();
  ev.stopPropagation();
  emit("selectAudioTrack", at.id);
  ctxMenu.value = {
    x: Math.min(ev.clientX, Math.max(8, window.innerWidth - 180)),
    y: Math.min(ev.clientY, Math.max(8, window.innerHeight - 100)),
    target: { kind: "audio", id: at.id, muted: at.muted },
  };
}

function openOverlayContextMenu(ov: VideoImageOverlay, idx: number, total: number, ev: MouseEvent) {
  ev.preventDefault();
  ev.stopPropagation();
  emit("selectOverlay", ov.id);
  ctxMenu.value = {
    x: Math.min(ev.clientX, Math.max(8, window.innerWidth - 180)),
    y: Math.min(ev.clientY, Math.max(8, window.innerHeight - 140)),
    target: { kind: "overlay", id: ov.id, canUp: idx < total - 1, canDown: idx > 0 },
  };
}

function closeContextMenu() {
  ctxMenu.value = null;
}

function onContextMenuKeyDown(ev: KeyboardEvent) {
  if (ev.key === "Escape" && ctxMenu.value) {
    ev.stopPropagation();
    ctxMenu.value = null;
  }
}

onMounted(() => {
  window.addEventListener("pointerdown", closeContextMenu);
  window.addEventListener("keydown", onContextMenuKeyDown);
});

onBeforeUnmount(() => {
  cleanupActiveDrag?.();
  cleanupTrackReorder?.();
  window.removeEventListener("pointerdown", closeContextMenu);
  window.removeEventListener("keydown", onContextMenuKeyDown);
});
</script>

<template>
  <div class="flex-1 min-h-0 flex flex-col gap-1.5 select-none" @wheel="onTimelineWheel">
    <div class="shrink-0 relative flex items-center justify-between text-[11px] text-[var(--text-secondary)] font-mono">
      <div class="flex items-center gap-1.5 min-w-[70px]">
        <span
          v-if="extendHint?.side === 'left'"
          class="px-1.5 py-0.5 rounded-full bg-[var(--accent)] text-white text-[10px] font-sans font-medium shadow-sm"
        >
          ← {{ t("timeline.extendLeft", { s: extendHint.sec.toFixed(1) }) }}
        </span>
      </div>
      <span class="text-[var(--text-primary)] font-semibold">
        {{
          t("timeline.current", {
            cur: formatDuration(currentTimeSec, true),
            dur: formatDuration(safeDuration, true),
          })
        }}
      </span>
      <div class="flex items-center justify-end gap-1.5 min-w-[70px]">
          <div class="inline-flex items-center rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] overflow-hidden text-[10px] font-mono">
            <button
              type="button"
              class="px-1 py-0.5 hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer disabled:opacity-40"
              :disabled="timelineZoom <= 1"
              @click="adjustTimelineZoom(1 / 1.25)"
            >
              −
            </button>
            <button
              type="button"
              class="px-1.5 py-0.5 hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
              :title="t('timeline.zoomReset')"
              @click="resetTimelineZoom"
            >
              {{ timelineZoom.toFixed(1) }}×
            </button>
            <button
              type="button"
              class="px-1 py-0.5 hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer disabled:opacity-40"
              :disabled="timelineZoom >= 12"
              @click="adjustTimelineZoom(1.25)"
            >
              +
            </button>
          </div>
          <button
            type="button"
            class="inline-flex items-center gap-1 px-1.5 py-0.5 rounded border text-[10px] font-sans cursor-pointer transition-colors"
            :class="
              snapEnabled
                ? 'bg-[var(--accent-soft)] border-[var(--accent)]/60 text-[var(--accent)] font-medium'
                : 'bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-muted)] hover:text-[var(--text-primary)]'
            "
            :title="t('timeline.snapTitle')"
            @click="snapEnabled = !snapEnabled"
          >
            <svg
              width="10"
              height="10"
              viewBox="0 0 16 16"
              fill="none"
              stroke="currentColor"
              stroke-width="1.8"
              stroke-linecap="round"
            >
              <path d="M4 3v5a4 4 0 0 0 8 0V3" />
              <line x1="2.5" y1="5.5" x2="5.5" y2="5.5" />
              <line x1="10.5" y1="5.5" x2="13.5" y2="5.5" />
            </svg>
            <span>{{ t("timeline.snap") }}</span>
          </button>
      </div>
    </div>

    <!-- Fixed left labels + horizontally scrollable zoomed ruler & track lanes -->
    <div class="flex-1 min-h-0 overflow-y-auto overflow-x-hidden flex items-start gap-2 pr-0.5">
      <!-- Fixed Left Track Labels -->
      <div class="w-16 shrink-0 flex flex-col gap-1.5 pb-1">
        <div class="h-4 shrink-0" />

        <div
          v-for="{ ov, idx } in reversedOverlays"
          :key="`lbl_${ov.id}`"
          data-track-group="overlay"
          :data-track-id="ov.id"
          class="h-7 shrink-0 flex items-center justify-end transition-opacity rounded"
          :class="[
            trackReorderDrag?.group === 'overlay' && trackReorderDrag.fromId === ov.id ? 'opacity-45' : '',
            trackReorderDrag?.group === 'overlay' && trackReorderDrag.overId === ov.id
              ? trackReorderDrag.pos === 'before'
                ? 'shadow-[inset_0_2px_0_var(--accent)]'
                : 'shadow-[inset_0_-2px_0_var(--accent)]'
              : '',
          ]"
        >
          <button
            type="button"
            class="w-full h-full flex items-center justify-end gap-1 pr-1 text-[10.5px] cursor-grab active:cursor-grabbing transition-colors"
            :class="
              ov.id === selectedOverlayId
                ? ov.kind === 'color'
                  ? 'text-[var(--clip-violet-text)] font-semibold'
                  : ov.kind === 'text'
                    ? 'text-[var(--clip-rose-text)] font-semibold'
                    : 'text-[var(--clip-amber-text)] font-semibold'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
            "
            :title="`${t('editor.dragReorderHint')}`"
            @pointerdown="(e) => beginTrackReorder('overlay', ov.id, e)"
            @click="
              emit('selectOverlay', ov.id);
              emit('seek', ov.startSec);
            "
            @contextmenu="openOverlayContextMenu(ov, idx, (overlays || []).length, $event)"
          >
            <span
              v-if="ov.kind === 'color'"
              class="w-3.5 h-3.5 rounded-sm border border-[var(--border-strong)] shrink-0"
              :style="{ backgroundColor: ov.color || '#000000' }"
            />
            <img
              v-else-if="ov.kind !== 'text'"
              :src="ov.previewUrl || toMediaUrl(ov.imagePath)"
              draggable="false"
              class="w-4 h-4 rounded-sm object-cover border border-white/15 shrink-0"
            />
            <span class="truncate">
              {{
                ov.kind === "color"
                  ? t("timeline.colorShort", { n: idx + 1 })
                  : ov.kind === "text"
                    ? t("timeline.textShort", { n: idx + 1 })
                    : t("timeline.imgShort", { n: idx + 1 })
              }}
            </span>
          </button>
        </div>

        <div
          v-for="{ vt, idx } in reversedVideoTracks"
          :key="`lbl_${vt.id}`"
          data-track-group="video"
          :data-track-id="vt.id"
          class="h-7 shrink-0 flex items-center justify-end transition-opacity rounded"
          :class="[
            trackReorderDrag?.group === 'video' && trackReorderDrag.fromId === vt.id ? 'opacity-45' : '',
            trackReorderDrag?.group === 'video' && trackReorderDrag.overId === vt.id
              ? trackReorderDrag.pos === 'before'
                ? 'shadow-[inset_0_2px_0_var(--accent)]'
                : 'shadow-[inset_0_-2px_0_var(--accent)]'
              : '',
          ]"
        >
          <button
            type="button"
            class="w-full h-full flex items-center justify-end gap-1 pr-1 text-[10.5px] cursor-grab active:cursor-grabbing transition-colors"
            :class="
              vt.id === selectedVideoTrackId
                ? 'text-[var(--clip-sky-text)] font-semibold'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
            "
            :title="`${vt.title} · ${t('editor.dragReorderHint')}`"
            @pointerdown="(e) => beginTrackReorder('video', vt.id, e)"
            @click="
              emit('selectVideoTrack', vt.id);
              emit('seek', vt.startSec);
            "
            @contextmenu="openVideoClipContextMenu(vt, $event)"
          >
            <span class="truncate">{{ t("timeline.vidShort", { n: idx + 2 }) }}</span>
          </button>
        </div>

        <div
          class="h-8 shrink-0 flex items-center justify-end text-[10.5px] font-medium text-[var(--text-muted)] pr-1 truncate"
          :title="isVideo ? t('editor.rightClickTip') : ''"
        >
          {{ isVideo ? t("timeline.mainTrack") : t("editor.mainAudioTrack") }}
        </div>

        <div
          v-for="(at, idx) in audioTracks || []"
          :key="`lbl_${at.id}`"
          class="h-7 shrink-0 flex items-center justify-end"
        >
          <button
            type="button"
            class="w-full h-full flex items-center justify-end gap-1 pr-1 text-[10.5px] cursor-pointer transition-colors"
            :class="
              at.id === selectedAudioTrackId
                ? 'text-[var(--clip-emerald-text)] font-semibold'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
            "
            :title="at.title"
            @click="
              emit('selectAudioTrack', at.id);
              emit('seek', at.startSec);
            "
            @contextmenu="openAudioClipContextMenu(at, $event)"
          >
            <span class="truncate">{{ t("timeline.audShort", { n: idx + 1 }) }}</span>
          </button>
        </div>
      </div>

      <!-- Horizontally Scrollable Zoomed Timeline Area -->
      <div
        ref="hScrollRef"
        class="flex-1 min-w-0"
        :class="timelineZoom > 1 ? 'overflow-x-auto overflow-y-hidden' : 'overflow-hidden'"
      >
        <div
          class="relative flex flex-col gap-1.5 pb-1"
          :style="{
            width: timelineZoom > 1 ? `${timelineZoom * 100}%` : '100%',
            minWidth: '100%',
          }"
        >
          <!-- Shared Time Ruler -->
          <div
            class="relative h-4 shrink-0 cursor-pointer"
            @pointerdown="beginPlayheadDrag"
          >
            <div
              v-for="tick in rulerTicks"
              :key="tick.sec"
              class="absolute top-0 bottom-0 flex flex-col justify-end pointer-events-none"
              :style="{ left: `${tick.pct}%` }"
            >
              <span
                class="text-[9.5px] font-mono leading-none text-[var(--text-muted)] mb-0.5 whitespace-nowrap"
                :class="
                  tick.align === 'left'
                    ? ''
                    : tick.align === 'right'
                      ? '-translate-x-full'
                      : '-translate-x-1/2'
                "
              >
                {{ tick.label }}
              </span>
              <div class="w-px h-1.5 bg-[var(--border-strong)]" />
            </div>
            <!-- Ruler playhead cap -->
            <div
              class="absolute bottom-0 -translate-x-1/2 w-2.5 h-2.5 rounded-t-[2px] bg-[var(--text-primary)] shadow pointer-events-none z-20"
              :style="{ left: `${playPct}%`, clipPath: 'polygon(0 0, 100% 0, 100% 55%, 50% 100%, 0 55%)' }"
            />
          </div>

          <!-- Overlay Track Lanes -->
          <div
            v-for="{ ov, idx } in reversedOverlays"
            :key="ov.id"
            data-track-group="overlay"
            :data-track-id="ov.id"
            class="relative h-7 shrink-0 rounded-md bg-[var(--bg-elevated)]/80 border border-[var(--border-subtle)] cursor-pointer overflow-hidden transition-opacity"
            :class="[
              trackReorderDrag?.group === 'overlay' && trackReorderDrag.fromId === ov.id ? 'opacity-45' : '',
              trackReorderDrag?.group === 'overlay' && trackReorderDrag.overId === ov.id
                ? trackReorderDrag.pos === 'before'
                  ? 'shadow-[inset_0_2px_0_var(--accent)]'
                  : 'shadow-[inset_0_-2px_0_var(--accent)]'
                : '',
            ]"
            @pointerdown="onLaneSeek"
          >
            <div
              class="absolute inset-y-0.5 rounded flex items-center justify-center px-2 text-[10px] font-mono cursor-grab active:cursor-grabbing border transition-colors overflow-hidden"
              :class="
                ov.kind === 'color'
                  ? ov.id === selectedOverlayId
                    ? 'bg-violet-500/35 border-violet-500 text-[var(--clip-violet-text)] shadow-sm'
                    : 'bg-violet-500/20 border-violet-500/55 text-[var(--clip-violet-text)] hover:bg-violet-500/30'
                  : ov.kind === 'text'
                    ? ov.id === selectedOverlayId
                      ? 'bg-rose-500/35 border-rose-500 text-[var(--clip-rose-text)] shadow-sm'
                      : 'bg-rose-500/20 border-rose-500/55 text-[var(--clip-rose-text)] hover:bg-rose-500/30'
                    : ov.id === selectedOverlayId
                      ? 'bg-amber-500/35 border-amber-500 text-[var(--clip-amber-text)] shadow-sm'
                      : 'bg-amber-500/20 border-amber-500/55 text-[var(--clip-amber-text)] hover:bg-amber-500/30'
              "
              :style="{
                left: `${(ov.startSec / safeDuration) * 100}%`,
                width: `${Math.max(2, ((ov.endSec - ov.startSec) / safeDuration) * 100)}%`,
              }"
              :title="
                ov.kind === 'text'
                  ? `${ov.text || ''} (${formatDuration(ov.startSec, true)} – ${formatDuration(ov.endSec, true)})`
                  : t('timeline.clipTooltip', {
                      n: idx + 1,
                      s: formatDuration(ov.startSec, true),
                      e: formatDuration(ov.endSec, true),
                    })
              "
              @pointerdown="(e) => beginClipDrag('overlay', ov, 'move', e)"
              @contextmenu="openOverlayContextMenu(ov, idx, (overlays || []).length, $event)"
            >
              <div
                class="absolute left-0 inset-y-0 w-2 cursor-ew-resize hover:bg-white/30"
                :title="t('timeline.dragClipStart')"
                @pointerdown="(e) => beginClipDrag('overlay', ov, 'left', e)"
              />
              <span class="truncate pointer-events-none">
                <template v-if="ov.kind === 'text'">{{ (ov.text || "").replace(/\n/g, " ") }} </template>
                <template v-else-if="ov.kind === 'color'">{{ ov.color || "#000000" }} </template>
                ({{ ov.startSec.toFixed(1) }}–{{ ov.endSec.toFixed(1) }}s)
              </span>
              <div
                class="absolute right-0 inset-y-0 w-2 cursor-ew-resize hover:bg-white/30"
                :title="t('timeline.dragClipEnd')"
                @pointerdown="(e) => beginClipDrag('overlay', ov, 'right', e)"
              />
            </div>
          </div>

          <!-- Additional Video Track Lanes -->
          <div
            v-for="{ vt } in reversedVideoTracks"
            :key="vt.id"
            data-track-group="video"
            :data-track-id="vt.id"
            class="relative h-7 shrink-0 rounded-md bg-[var(--bg-elevated)]/80 border border-[var(--border-subtle)] cursor-pointer overflow-hidden transition-opacity"
            :class="[
              trackReorderDrag?.group === 'video' && trackReorderDrag.fromId === vt.id ? 'opacity-45' : '',
              trackReorderDrag?.group === 'video' && trackReorderDrag.overId === vt.id
                ? trackReorderDrag.pos === 'before'
                  ? 'shadow-[inset_0_2px_0_var(--accent)]'
                  : 'shadow-[inset_0_-2px_0_var(--accent)]'
                : '',
            ]"
            @pointerdown="onLaneSeek"
          >
            <div
              class="absolute inset-y-0.5 rounded flex items-center justify-center px-2 text-[10px] font-mono cursor-grab active:cursor-grabbing border transition-colors overflow-hidden"
              :class="
                vt.id === selectedVideoTrackId
                  ? 'bg-sky-500/35 border-sky-500 text-[var(--clip-sky-text)] shadow-sm'
                  : 'bg-sky-500/20 border-sky-500/55 text-[var(--clip-sky-text)] hover:bg-sky-500/30'
              "
              :style="{
                left: `${(vt.startSec / safeDuration) * 100}%`,
                width: `${Math.max(2, ((vt.endSec - vt.startSec) / safeDuration) * 100)}%`,
              }"
              :title="`${vt.title} · ${t('editor.rightClickTip')}`"
              @pointerdown="
                (e) =>
                  beginClipDrag(
                    'video',
                    {
                      id: vt.id,
                      startSec: vt.startSec,
                      endSec: vt.endSec,
                      maxDurSec: Math.max(0.2, vt.sourceDurationSec - vt.trimInSec),
                    },
                    'move',
                    e
                  )
              "
              @contextmenu="openVideoClipContextMenu(vt, $event)"
            >
              <div
                class="absolute left-0 inset-y-0 w-2 cursor-ew-resize hover:bg-sky-300/60"
                :title="t('timeline.dragClipStart')"
                @pointerdown="
                  (e) =>
                    beginClipDrag(
                      'video',
                      {
                        id: vt.id,
                        startSec: vt.startSec,
                        endSec: vt.endSec,
                        maxDurSec: Math.max(0.2, vt.sourceDurationSec - vt.trimInSec),
                      },
                      'left',
                      e
                    )
                "
              />
              <span class="truncate pointer-events-none">
                {{ vt.title }} ({{ vt.startSec.toFixed(1) }}–{{ vt.endSec.toFixed(1) }}s){{
                  vt.audioDetached ? " · 🔇" : ""
                }}
              </span>
              <div
                class="absolute right-0 inset-y-0 w-2 cursor-ew-resize hover:bg-sky-300/60"
                :title="t('timeline.dragClipEnd')"
                @pointerdown="
                  (e) =>
                    beginClipDrag(
                      'video',
                      {
                        id: vt.id,
                        startSec: vt.startSec,
                        endSec: vt.endSec,
                        maxDurSec: Math.max(0.2, vt.sourceDurationSec - vt.trimInSec),
                      },
                      'right',
                      e
                    )
                "
              />
            </div>
          </div>

          <!-- Video 1 / Main Track Lane -->
          <div
            ref="trackRef"
            class="relative h-8 shrink-0 rounded-md bg-[var(--bg-elevated)]/80 border border-[var(--border-subtle)] cursor-pointer overflow-hidden"
            @pointerdown="onLaneSeek"
          >
            <div
              class="absolute inset-y-0.5 rounded flex items-center justify-center px-3 text-[10.5px] font-mono border bg-[var(--accent-soft)] border-[var(--accent)] text-[var(--text-primary)] cursor-grab active:cursor-grabbing shadow-sm overflow-hidden"
              :style="{
                left: `${mainStartPct}%`,
                width: `${mainWidthPct}%`,
              }"
              :title="`${mainTitle || t('timeline.mainTrack')} · ${t('timeline.mainClipTip')}${isVideo ? ' · ' + t('editor.rightClickTip') : ''}`"
              @pointerdown="(e) => beginMainClipDrag('move', e)"
              @contextmenu="openMainContextMenu"
            >
              <div
                class="absolute left-0 inset-y-0 w-2.5 bg-[var(--accent)]/85 hover:bg-[var(--accent)] cursor-ew-resize flex items-center justify-center"
                :title="t('timeline.dragStart')"
                @pointerdown.stop="(e) => beginMainClipDrag('left', e)"
              >
                <div class="w-0.5 h-3.5 bg-white/85 rounded-full" />
              </div>
              <span class="truncate pointer-events-none">
                {{ mainTitle || (isVideo ? t("timeline.mainTrack") : t("editor.mainAudioTrack")) }}
                ({{ mainStartSec.toFixed(1) }}–{{ mainEndSec.toFixed(1) }}s){{
                  isVideo && mainAudioDetached ? ` · ${t("editor.audioDetachedBadge")}` : ""
                }}
              </span>
              <div
                class="absolute right-0 inset-y-0 w-2.5 bg-[var(--accent)]/85 hover:bg-[var(--accent)] cursor-ew-resize flex items-center justify-center"
                :title="t('timeline.dragEnd')"
                @pointerdown.stop="(e) => beginMainClipDrag('right', e)"
              >
                <div class="w-0.5 h-3.5 bg-white/85 rounded-full" />
              </div>
            </div>
          </div>

          <!-- Audio Track Lanes -->
          <div
            v-for="at in audioTracks || []"
            :key="at.id"
            class="relative h-7 shrink-0 rounded-md bg-[var(--bg-elevated)]/80 border border-[var(--border-subtle)] cursor-pointer overflow-hidden"
            @pointerdown="onLaneSeek"
          >
            <div
              class="absolute inset-y-0.5 rounded flex items-center justify-center px-2 text-[10px] font-mono cursor-grab active:cursor-grabbing border transition-colors overflow-hidden"
              :class="[
                at.muted ? 'opacity-50' : '',
                at.id === selectedAudioTrackId
                  ? 'bg-emerald-500/35 border-emerald-500 text-[var(--clip-emerald-text)] shadow-sm'
                  : 'bg-emerald-500/20 border-emerald-500/55 text-[var(--clip-emerald-text)] hover:bg-emerald-500/30',
              ]"
              :style="{
                left: `${(at.startSec / safeDuration) * 100}%`,
                width: `${Math.max(2, ((at.endSec - at.startSec) / safeDuration) * 100)}%`,
              }"
              :title="at.title"
              @pointerdown="
                (e) =>
                  beginClipDrag(
                    'audio',
                    {
                      id: at.id,
                      startSec: at.startSec,
                      endSec: at.endSec,
                      maxDurSec: Math.max(0.2, at.sourceDurationSec - at.trimInSec),
                    },
                    'move',
                    e
                  )
              "
              @contextmenu="openAudioClipContextMenu(at, $event)"
            >
              <div
                class="absolute left-0 inset-y-0 w-2 cursor-ew-resize hover:bg-emerald-300/60"
                :title="t('timeline.dragClipStart')"
                @pointerdown="
                  (e) =>
                    beginClipDrag(
                      'audio',
                      {
                        id: at.id,
                        startSec: at.startSec,
                        endSec: at.endSec,
                        maxDurSec: Math.max(0.2, at.sourceDurationSec - at.trimInSec),
                      },
                      'left',
                      e
                    )
                "
              />
              <span class="truncate pointer-events-none">
                {{ at.muted ? "🔇 " : "♪ " }}{{ at.title }} ({{ at.startSec.toFixed(1) }}–{{
                  at.endSec.toFixed(1)
                }}s)
              </span>
              <div
                class="absolute right-0 inset-y-0 w-2 cursor-ew-resize hover:bg-emerald-300/60"
                :title="t('timeline.dragClipEnd')"
                @pointerdown="
                  (e) =>
                    beginClipDrag(
                      'audio',
                      {
                        id: at.id,
                        startSec: at.startSec,
                        endSec: at.endSec,
                        maxDurSec: Math.max(0.2, at.sourceDurationSec - at.trimInSec),
                      },
                      'right',
                      e
                    )
                "
              />
            </div>
          </div>

          <!-- Single continuous snap guide line across ruler & all tracks -->
          <div
            v-if="snapLinePct !== null"
            class="absolute top-0 bottom-0 w-px bg-amber-500 shadow-[0_0_6px_rgba(245,158,11,0.85)] pointer-events-none z-20"
            :style="{ left: `${snapLinePct}%` }"
          />

          <!-- Single continuous playhead line across all tracks -->
          <div
            class="absolute top-4 bottom-0 w-0.5 bg-[var(--text-primary)]/90 shadow pointer-events-none z-10"
            :style="{ left: `${playPct}%` }"
          />
        </div>
      </div>
    </div>

    <!-- Track Right-Click Context Menu -->
    <div
      v-if="ctxMenu"
      class="fixed z-50 min-w-[155px] py-1 rounded-lg bg-[#14161b]/95 border border-white/15 shadow-2xl text-xs text-white"
      :style="{ left: `${ctxMenu.x}px`, top: `${ctxMenu.y}px` }"
      @pointerdown.stop
    >
      <template v-if="ctxMenu.target.kind === 'main'">
        <button
          v-if="!mainAudioDetached"
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="
            emit('detachMainAudio');
            closeContextMenu();
          "
        >
          {{ t("timeline.mainContextDetach") }}
        </button>
        <button
          v-else
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="
            emit('restoreMainAudio');
            closeContextMenu();
          "
        >
          {{ t("timeline.mainContextRestore") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="
            emit('duplicateMainTrack');
            closeContextMenu();
          "
        >
          {{ t("timeline.clipContextDuplicate") }}
        </button>
      </template>

      <template v-else-if="ctxMenu.target.kind === 'video'">
        <button
          v-if="ctxMenu.target.hasAudio && !ctxMenu.target.detached"
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="
            emit('detachVideoTrackAudio', ctxMenu.target.id);
            closeContextMenu();
          "
        >
          {{ t("timeline.clipContextDetach") }}
        </button>
        <button
          v-else-if="ctxMenu.target.hasAudio && ctxMenu.target.detached"
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="
            emit('restoreVideoTrackAudio', ctxMenu.target.id);
            closeContextMenu();
          "
        >
          {{ t("editor.restoreAudio") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="
            emit('duplicateVideoTrack', ctxMenu.target.id);
            closeContextMenu();
          "
        >
          {{ t("timeline.clipContextDuplicate") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left text-red-400 hover:bg-white/10 cursor-pointer"
          @click="
            emit('removeVideoTrack', ctxMenu.target.id);
            closeContextMenu();
          "
        >
          {{ t("timeline.clipContextDelete") }}
        </button>
      </template>

      <template v-else-if="ctxMenu.target.kind === 'audio'">
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="
            emit('toggleMuteAudioTrack', ctxMenu.target.id);
            closeContextMenu();
          "
        >
          {{ ctxMenu.target.muted ? t("editor.unmuteTrack") : t("editor.muteTrack") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="
            emit('duplicateAudioTrack', ctxMenu.target.id);
            closeContextMenu();
          "
        >
          {{ t("timeline.clipContextDuplicate") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left text-red-400 hover:bg-white/10 cursor-pointer"
          @click="
            emit('removeAudioTrack', ctxMenu.target.id);
            closeContextMenu();
          "
        >
          {{ t("timeline.clipContextDelete") }}
        </button>
      </template>

      <template v-else-if="ctxMenu.target.kind === 'overlay'">
        <button
          type="button"
          :disabled="!ctxMenu.target.canUp"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed"
          @click="
            emit('moveOverlayLayer', { id: ctxMenu.target.id, dir: 1 });
            closeContextMenu();
          "
        >
          {{ t("editor.layerUp") }}
        </button>
        <button
          type="button"
          :disabled="!ctxMenu.target.canDown"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed"
          @click="
            emit('moveOverlayLayer', { id: ctxMenu.target.id, dir: -1 });
            closeContextMenu();
          "
        >
          {{ t("editor.layerDown") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="
            emit('duplicateOverlay', ctxMenu.target.id);
            closeContextMenu();
          "
        >
          {{ t("timeline.clipContextDuplicate") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left text-red-400 hover:bg-white/10 cursor-pointer"
          @click="
            emit('removeOverlay', ctxMenu.target.id);
            closeContextMenu();
          "
        >
          {{ t("timeline.clipContextDelete") }}
        </button>
      </template>
    </div>
  </div>
</template>
