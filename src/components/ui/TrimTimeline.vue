<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { toMediaUrl } from "@/api/tauri";
import { useI18n } from "@/i18n";
import { formatDuration } from "@/utils/format";
import type { VideoImageOverlay } from "@/types/models";

const props = defineProps<{
  durationSec: number;
  currentTimeSec: number;
  trimStartSec: number;
  trimEndSec: number;
  overlays?: VideoImageOverlay[];
  selectedOverlayId?: string | null;
}>();

const emit = defineEmits<{
  "update:trimStartSec": [value: number];
  "update:trimEndSec": [value: number];
  seek: [sec: number];
  selectOverlay: [id: string];
  updateOverlayTime: [payload: { id: string; startSec: number; endSec: number }];
}>();

const { t } = useI18n();
const trackRef = ref<HTMLDivElement | null>(null);
const dragging = ref<"start" | "end" | "playhead" | "overlay" | null>(null);
let cleanupActiveDrag: (() => void) | null = null;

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

function beginOverlayDrag(
  ov: VideoImageOverlay,
  mode: "move" | "left" | "right",
  ev: PointerEvent
) {
  ev.preventDefault();
  ev.stopPropagation();
  cleanupActiveDrag?.();
  emit("selectOverlay", ov.id);

  const trackEl = trackRef.value;
  if (!trackEl) return;
  const rect = trackEl.getBoundingClientRect();
  if (rect.width <= 0) return;

  dragging.value = "overlay";
  const originClientX = ev.clientX;
  const origStart = ov.startSec;
  const origEnd = Math.max(ov.startSec + 0.1, ov.endSec);
  const segLen = Math.max(0.1, origEnd - origStart);
  const minSeg = 0.1;

  // Jump playhead into the overlay segment if currently outside it so user sees the image immediately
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
      nextStart = roundTime(Math.min(origEnd - minSeg, Math.max(0, origStart + deltaSec)));
      emit("seek", nextStart);
    } else {
      nextEnd = roundTime(Math.max(origStart + minSeg, Math.min(safeDuration.value, origEnd + deltaSec)));
      emit("seek", nextEnd);
    }

    emit("updateOverlayTime", {
      id: ov.id,
      startSec: nextStart,
      endSec: nextEnd,
    });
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

function onOverlayTrackSeek(ev: PointerEvent) {
  ev.preventDefault();
  const sec = clientXToSec(ev.clientX, ev.currentTarget as HTMLElement | null);
  emit("seek", sec);
}

onBeforeUnmount(() => {
  cleanupActiveDrag?.();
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

    <!-- Main video/audio trim track -->
    <div class="flex items-center gap-2">
      <div
        v-if="overlays && overlays.length > 0"
        class="w-16 shrink-0 text-[10.5px] font-medium text-[var(--text-muted)] text-right pr-1"
      >
        {{ t("timeline.mainTrack") }}
      </div>
      <div
        ref="trackRef"
        class="relative flex-1 h-9 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] cursor-pointer overflow-visible"
        @pointerdown="(e) => beginDrag('playhead', e)"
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
          class="absolute inset-y-0 border-y-2 border-[var(--accent)] bg-[var(--accent-soft)] pointer-events-none"
          :style="{ left: `${startPct}%`, width: `${Math.max(0, endPct - startPct)}%` }"
        />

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

    <!-- Dedicated multi-track image overlay timeline -->
    <div
      v-if="overlays && overlays.length > 0"
      class="space-y-1.5 max-h-28 overflow-y-auto pr-0.5"
    >
      <div
        v-for="(ov, idx) in overlays"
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
          @pointerdown="onOverlayTrackSeek"
        >
          <!-- Draggable / resizable image time-range clip -->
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
            @pointerdown="(e) => beginOverlayDrag(ov, 'move', e)"
          >
            <!-- Left resize handle -->
            <div
              class="absolute left-0 inset-y-0 w-2 cursor-ew-resize hover:bg-amber-300/60"
              :title="t('timeline.dragClipStart')"
              @pointerdown="(e) => beginOverlayDrag(ov, 'left', e)"
            />

            <span class="truncate pointer-events-none">
              {{ ov.startSec.toFixed(1) }}s – {{ ov.endSec.toFixed(1) }}s
            </span>

            <!-- Right resize handle -->
            <div
              class="absolute right-0 inset-y-0 w-2 cursor-ew-resize hover:bg-amber-300/60"
              :title="t('timeline.dragClipEnd')"
              @pointerdown="(e) => beginOverlayDrag(ov, 'right', e)"
            />
          </div>

          <!-- Aligned playhead indicator -->
          <div
            class="absolute inset-y-0 w-0.5 bg-white/85 pointer-events-none z-10"
            :style="{ left: `${playPct}%` }"
          />
        </div>
      </div>
    </div>
  </div>
</template>
