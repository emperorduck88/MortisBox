<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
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
  trimStartSec: number;
  trimEndSec: number;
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
  "update:trimStartSec": [value: number];
  "update:trimEndSec": [value: number];
  seek: [sec: number];
  selectOverlay: [id: string];
  updateOverlayTime: [payload: { id: string; startSec: number; endSec: number }];
  selectVideoTrack: [id: string];
  updateVideoTrackTime: [payload: { id: string; startSec: number; endSec: number }];
  detachVideoTrackAudio: [id: string];
  removeVideoTrack: [id: string];
  selectAudioTrack: [id: string];
  updateAudioTrackTime: [payload: { id: string; startSec: number; endSec: number }];
  toggleMuteAudioTrack: [id: string];
  removeAudioTrack: [id: string];
  detachMainAudio: [];
  restoreMainAudio: [];
}>();

const { t } = useI18n();
const trackRef = ref<HTMLDivElement | null>(null);
const dragging = ref<"start" | "end" | "playhead" | "clip" | null>(null);
let cleanupActiveDrag: (() => void) | null = null;

interface ContextMenuState {
  x: number;
  y: number;
  target:
    | { kind: "main" }
    | { kind: "video"; id: string; hasAudio: boolean; detached: boolean }
    | { kind: "audio"; id: string; muted: boolean };
}
const ctxMenu = ref<ContextMenuState | null>(null);

const hasExtraTracks = computed(
  () =>
    (props.overlays?.length ?? 0) > 0 ||
    (props.videoTracks?.length ?? 0) > 0 ||
    (props.audioTracks?.length ?? 0) > 0
);

const safeDuration = computed(() => Math.max(0.1, props.durationSec));
const startPct = computed(() => (props.trimStartSec / safeDuration.value) * 100);
const endPct = computed(() => (props.trimEndSec / safeDuration.value) * 100);
const playPct = computed(() =>
  Math.min(100, Math.max(0, (props.currentTimeSec / safeDuration.value) * 100))
);

function roundTime(val: number): number {
  return Number(Math.max(0, Math.min(safeDuration.value, val)).toFixed(2));
}

function clientXToSec(clientX: number, el?: HTMLElement | null): number {
  const target = el ?? trackRef.value;
  if (!target) return 0;
  const rect = target.getBoundingClientRect();
  if (rect.width <= 0) return 0;
  const ratio = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
  return Number((ratio * safeDuration.value).toFixed(2));
}

function beginDrag(kind: "start" | "end" | "playhead", ev: PointerEvent) {
  if (ev.button !== 0) return;
  ctxMenu.value = null;
  ev.preventDefault();
  cleanupActiveDrag?.();
  dragging.value = kind;
  const onMove = (e: PointerEvent) => {
    const sec = clientXToSec(e.clientX);
    if (dragging.value === "start") {
      const clamped = Math.min(sec, Math.max(0, props.trimEndSec - 0.2));
      emit("update:trimStartSec", clamped);
      emit("seek", clamped);
    } else if (dragging.value === "end") {
      const clamped = Math.max(
        sec,
        Math.min(safeDuration.value, props.trimStartSec + 0.2)
      );
      emit("update:trimEndSec", clamped);
      emit("seek", clamped);
    } else if (dragging.value === "playhead") {
      emit("seek", sec);
    }
  };
  const onUp = () => {
    dragging.value = null;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    cleanupActiveDrag = null;
  };
  cleanupActiveDrag = onUp;
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  onMove(ev);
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

  if (laneKind === "overlay") emit("selectOverlay", clip.id);
  else if (laneKind === "video") emit("selectVideoTrack", clip.id);
  else emit("selectAudioTrack", clip.id);

  const trackEl = trackRef.value;
  if (!trackEl) return;
  const rect = trackEl.getBoundingClientRect();
  if (rect.width <= 0) return;

  dragging.value = "clip";
  const originClientX = ev.clientX;
  const origStart = clip.startSec;
  const origEnd = Math.max(clip.startSec + 0.1, clip.endSec);
  const segLen = Math.max(0.1, origEnd - origStart);
  const minSeg = 0.1;
  const maxSpan = clip.maxDurSec && clip.maxDurSec > 0 ? clip.maxDurSec : safeDuration.value;

  if (props.currentTimeSec < origStart || props.currentTimeSec > origEnd) {
    emit("seek", origStart);
  }

  const onMove = (e: PointerEvent) => {
    const deltaSec = ((e.clientX - originClientX) / rect.width) * safeDuration.value;
    let nextStart = origStart;
    let nextEnd = origEnd;

    if (mode === "move") {
      const maxStart = Math.max(0, safeDuration.value - segLen);
      nextStart = roundTime(Math.min(maxStart, Math.max(0, origStart + deltaSec)));
      nextEnd = roundTime(Math.min(safeDuration.value, nextStart + segLen));
      emit("seek", nextStart);
    } else if (mode === "left") {
      const minStart = Math.max(0, origEnd - maxSpan);
      nextStart = roundTime(Math.min(origEnd - minSeg, Math.max(minStart, origStart + deltaSec)));
      emit("seek", nextStart);
    } else {
      const maxEnd = Math.min(safeDuration.value, origStart + maxSpan);
      nextEnd = roundTime(Math.max(origStart + minSeg, Math.min(maxEnd, origEnd + deltaSec)));
      emit("seek", nextEnd);
    }

    const payload = { id: clip.id, startSec: nextStart, endSec: nextEnd };
    if (laneKind === "overlay") emit("updateOverlayTime", payload);
    else if (laneKind === "video") emit("updateVideoTrackTime", payload);
    else emit("updateAudioTrackTime", payload);
  };

  const onUp = () => {
    dragging.value = null;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    cleanupActiveDrag = null;
  };

  cleanupActiveDrag = onUp;
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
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

function closeContextMenu() {
  ctxMenu.value = null;
}

onMounted(() => {
  window.addEventListener("pointerdown", closeContextMenu);
});

onBeforeUnmount(() => {
  cleanupActiveDrag?.();
  window.removeEventListener("pointerdown", closeContextMenu);
});
</script>

<template>
  <div class="space-y-2 select-none">
    <div class="flex items-center justify-between text-[11px] text-[var(--text-secondary)] font-mono">
      <span>{{ t("timeline.start", { t: formatDuration(trimStartSec, true) }) }}</span>
      <span class="text-[var(--text-primary)] font-semibold">
        {{
          t("timeline.current", {
            cur: formatDuration(currentTimeSec, true),
            dur: formatDuration(Math.max(0, trimEndSec - trimStartSec), true),
          })
        }}
      </span>
      <span>{{ t("timeline.end", { t: formatDuration(trimEndSec, true) }) }}</span>
    </div>

    <!-- Main video/audio trim track (right-click video track to detach audio) -->
    <div class="flex items-center gap-2">
      <div
        v-if="hasExtraTracks || isVideo"
        class="w-16 shrink-0 text-[10.5px] font-medium text-[var(--text-muted)] text-right pr-1 truncate"
        :title="isVideo ? t('editor.rightClickTip') : ''"
      >
        {{ t("timeline.mainTrack") }}
      </div>
      <div
        ref="trackRef"
        class="relative flex-1 h-9 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] cursor-pointer overflow-visible"
        :title="isVideo ? t('editor.rightClickTip') : ''"
        @pointerdown="(e) => beginDrag('playhead', e)"
        @contextmenu="openMainContextMenu"
      >
        <!-- Excluded dim regions -->
        <div
          class="absolute inset-y-0 left-0 bg-black/50 rounded-l-lg pointer-events-none"
          :style="{ width: `${startPct}%` }"
        />
        <div
          class="absolute inset-y-0 right-0 bg-black/50 rounded-r-lg pointer-events-none"
          :style="{ width: `${100 - endPct}%` }"
        />

        <!-- Selected active trim range -->
        <div
          class="absolute inset-y-0 border-y-2 border-[var(--accent)] bg-[var(--accent-soft)] pointer-events-none flex items-center justify-center overflow-hidden"
          :style="{ left: `${startPct}%`, width: `${Math.max(0, endPct - startPct)}%` }"
        >
          <span
            v-if="isVideo && mainAudioDetached"
            class="px-1.5 py-0.5 rounded bg-black/45 text-[9.5px] text-amber-300 font-medium truncate"
          >
            {{ t("editor.audioDetachedBadge") }}
          </span>
        </div>

        <!-- Start handle -->
        <div
          class="absolute -top-0.5 -bottom-0.5 w-3 -ml-1.5 rounded bg-[var(--accent)] hover:bg-[var(--accent-hover)] cursor-ew-resize flex items-center justify-center shadow z-20"
          :style="{ left: `${startPct}%` }"
          :title="t('timeline.dragStart')"
          @pointerdown.stop="(e) => beginDrag('start', e)"
        >
          <div class="w-0.5 h-4 bg-white/85 rounded-full" />
        </div>

        <!-- End handle -->
        <div
          class="absolute -top-0.5 -bottom-0.5 w-3 -ml-1.5 rounded bg-[var(--accent)] hover:bg-[var(--accent-hover)] cursor-ew-resize flex items-center justify-center shadow z-20"
          :style="{ left: `${endPct}%` }"
          :title="t('timeline.dragEnd')"
          @pointerdown.stop="(e) => beginDrag('end', e)"
        >
          <div class="w-0.5 h-4 bg-white/85 rounded-full" />
        </div>

        <!-- Playhead line -->
        <div
          class="absolute -top-1 -bottom-1 w-0.5 bg-white shadow pointer-events-none z-10"
          :style="{ left: `${playPct}%` }"
        />
      </div>
    </div>

    <!-- Multi-track lanes: Video tracks, Image overlay tracks, Audio tracks -->
    <div
      v-if="hasExtraTracks"
      class="space-y-1.5 max-h-36 overflow-y-auto pr-0.5"
    >
      <!-- Additional Video Tracks (right-click to detach audio) -->
      <div
        v-for="(vt, idx) in videoTracks || []"
        :key="vt.id"
        class="flex items-center gap-2"
      >
        <button
          type="button"
          class="w-16 shrink-0 flex items-center justify-end gap-1 pr-1 text-[10.5px] cursor-pointer transition-colors"
          :class="
            vt.id === selectedVideoTrackId
              ? 'text-sky-400 font-semibold'
              : 'text-[var(--text-muted)] hover:text-[var(--text-primary)]'
          "
          :title="vt.title"
          @click="
            emit('selectVideoTrack', vt.id);
            emit('seek', vt.startSec);
          "
          @contextmenu="openVideoClipContextMenu(vt, $event)"
        >
          <span class="truncate">{{ t("timeline.vidShort", { n: idx + 1 }) }}</span>
        </button>

        <div
          class="relative flex-1 h-7 rounded-md bg-[var(--bg-elevated)]/80 border border-[var(--border-subtle)] cursor-pointer overflow-hidden"
          @pointerdown="onLaneSeek"
        >
          <div
            class="absolute inset-y-0.5 rounded flex items-center justify-center px-2 text-[10px] font-mono cursor-grab active:cursor-grabbing border transition-colors overflow-hidden"
            :class="
              vt.id === selectedVideoTrackId
                ? 'bg-sky-500/35 border-sky-400 text-sky-100 shadow-sm'
                : 'bg-sky-500/20 border-sky-500/50 text-sky-200/90 hover:bg-sky-500/30'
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
          <div
            class="absolute inset-y-0 w-0.5 bg-white/85 pointer-events-none z-10"
            :style="{ left: `${playPct}%` }"
          />
        </div>
      </div>

      <!-- Image Overlay Tracks -->
      <div
        v-for="(ov, idx) in overlays || []"
        :key="ov.id"
        class="flex items-center gap-2"
      >
        <button
          type="button"
          class="w-16 shrink-0 flex items-center justify-end gap-1 pr-1 text-[10.5px] cursor-pointer transition-colors"
          :class="
            ov.id === selectedOverlayId
              ? 'text-amber-400 font-semibold'
              : 'text-[var(--text-muted)] hover:text-[var(--text-primary)]'
          "
          :title="t('timeline.selectImg', { n: idx + 1 })"
          @click="
            emit('selectOverlay', ov.id);
            emit('seek', ov.startSec);
          "
        >
          <img
            :src="ov.previewUrl || toMediaUrl(ov.imagePath)"
            class="w-4 h-4 rounded-sm object-cover border border-white/15 shrink-0"
          />
          <span class="truncate">{{ t("timeline.imgShort", { n: idx + 1 }) }}</span>
        </button>

        <div
          class="relative flex-1 h-7 rounded-md bg-[var(--bg-elevated)]/80 border border-[var(--border-subtle)] cursor-pointer overflow-hidden"
          @pointerdown="onLaneSeek"
        >
          <div
            class="absolute inset-y-0.5 rounded flex items-center justify-center px-2 text-[10px] font-mono cursor-grab active:cursor-grabbing border transition-colors overflow-hidden"
            :class="
              ov.id === selectedOverlayId
                ? 'bg-amber-500/35 border-amber-400 text-amber-100 shadow-sm'
                : 'bg-amber-500/20 border-amber-500/50 text-amber-200/90 hover:bg-amber-500/30'
            "
            :style="{
              left: `${(ov.startSec / safeDuration) * 100}%`,
              width: `${Math.max(2, ((ov.endSec - ov.startSec) / safeDuration) * 100)}%`,
            }"
            :title="
              t('timeline.clipTooltip', {
                n: idx + 1,
                s: formatDuration(ov.startSec, true),
                e: formatDuration(ov.endSec, true),
              })
            "
            @pointerdown="(e) => beginClipDrag('overlay', ov, 'move', e)"
          >
            <div
              class="absolute left-0 inset-y-0 w-2 cursor-ew-resize hover:bg-amber-300/60"
              :title="t('timeline.dragClipStart')"
              @pointerdown="(e) => beginClipDrag('overlay', ov, 'left', e)"
            />
            <span class="truncate pointer-events-none">
              {{ ov.startSec.toFixed(1) }}s – {{ ov.endSec.toFixed(1) }}s
            </span>
            <div
              class="absolute right-0 inset-y-0 w-2 cursor-ew-resize hover:bg-amber-300/60"
              :title="t('timeline.dragClipEnd')"
              @pointerdown="(e) => beginClipDrag('overlay', ov, 'right', e)"
            />
          </div>
          <div
            class="absolute inset-y-0 w-0.5 bg-white/85 pointer-events-none z-10"
            :style="{ left: `${playPct}%` }"
          />
        </div>
      </div>

      <!-- Audio Tracks (added audio files + detached video audio) -->
      <div
        v-for="(at, idx) in audioTracks || []"
        :key="at.id"
        class="flex items-center gap-2"
      >
        <button
          type="button"
          class="w-16 shrink-0 flex items-center justify-end gap-1 pr-1 text-[10.5px] cursor-pointer transition-colors"
          :class="
            at.id === selectedAudioTrackId
              ? 'text-emerald-400 font-semibold'
              : 'text-[var(--text-muted)] hover:text-[var(--text-primary)]'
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

        <div
          class="relative flex-1 h-7 rounded-md bg-[var(--bg-elevated)]/80 border border-[var(--border-subtle)] cursor-pointer overflow-hidden"
          @pointerdown="onLaneSeek"
        >
          <div
            class="absolute inset-y-0.5 rounded flex items-center justify-center px-2 text-[10px] font-mono cursor-grab active:cursor-grabbing border transition-colors overflow-hidden"
            :class="[
              at.muted ? 'opacity-50' : '',
              at.id === selectedAudioTrackId
                ? 'bg-emerald-500/35 border-emerald-400 text-emerald-100 shadow-sm'
                : 'bg-emerald-500/20 border-emerald-500/50 text-emerald-200/90 hover:bg-emerald-500/30',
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
          <div
            class="absolute inset-y-0 w-0.5 bg-white/85 pointer-events-none z-10"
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
          class="w-full px-3 py-1.5 text-left text-red-400 hover:bg-white/10 cursor-pointer"
          @click="
            emit('removeAudioTrack', ctxMenu.target.id);
            closeContextMenu();
          "
        >
          {{ t("timeline.clipContextDelete") }}
        </button>
      </template>
    </div>
  </div>
</template>
