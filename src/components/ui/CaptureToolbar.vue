<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "@/i18n";
import {
  ANNOTATION_COLORS as COLORS,
  BRUSH_PRESETS,
  FONT_PRESETS,
  type useImageAnnotation,
} from "@/composables/useImageAnnotation";
import AppButton from "./AppButton.vue";
import AppIcon from "./AppIcon.vue";

const props = defineProps<{
  annotation: ReturnType<typeof useImageAnnotation>;
  ocrBusy: boolean;
  qrBusy: boolean;
  scrollHint?: string;
  scrollStarting?: boolean;
  scrollError?: string;
}>();
const emit = defineEmits<{
  startScroll: [];
  ocr: [];
  qr: [];
  finish: [action: "copy" | "save" | "pin" | "note"];
  cancel: [];
}>();
const { t } = useI18n();
const {
  tool, selectTool, strokeColor, brushSize, fontSize, pickedHex, isCustomPickedColor,
  showSubBar, undoStack, redoStack, undoOp, redoOp,
} = props.annotation;
const paletteOpen = defineModel<boolean>("paletteOpen", { default: false });
const paletteAbove = ref(false);
const sizeLabel = computed(() => {
  switch (tool.value) {
    case "text": return t("capture.fontSize");
    case "mosaic": return t("capture.mosaicStrength");
    case "blur": return t("capture.blurStrength");
    case "step": return t("capture.stepSize");
    default: return t("capture.strokeWidth");
  }
});
const size = computed({
  get: () => tool.value === "text" ? fontSize.value : brushSize.value,
  set: (value: number) => {
    if (tool.value === "text") fontSize.value = value;
    else brushSize.value = value;
  },
});

const tools = [
  ["select", "capture.toolSelect", "tool-select"],
  ["rect", "capture.toolRect", "tool-rect"],
  ["arrow", "capture.toolArrow", "tool-arrow"],
  ["pen", "capture.toolPen", "pencil"],
  ["mosaic", "capture.toolMosaic", "tool-mosaic"],
  ["blur", "capture.toolBlur", "tool-blur"],
  ["step", "capture.toolStep", "tool-step"],
  ["text", "capture.toolText", "tool-text"],
  ["eyedropper", "capture.toolEyedropper", "tool-eyedropper"],
] as const;

function togglePalette(e: MouseEvent) {
  paletteAbove.value = (e.currentTarget as HTMLElement).getBoundingClientRect().top >= 56;
  paletteOpen.value = !paletteOpen.value;
}

function scrollRow(e: WheelEvent) {
  (e.currentTarget as HTMLElement).scrollLeft += e.deltaY || e.deltaX;
}
</script>

<template>
  <div class="shot-tools flex flex-col whitespace-nowrap" @click="paletteOpen = false">
    <div class="tool-row flex flex-nowrap items-center [&>button]:inline-flex" @wheel.prevent="scrollRow">
      <button
        v-for="[id, label, icon] in tools" :key="id" type="button"
        :title="t(label)" :aria-label="t(label)" :aria-pressed="tool === id"
        @click="selectTool(id)"
      >
        <AppIcon :name="icon" :size="17" />
        <span class="tool-label">{{ t(label) }}</span>
      </button>
      <i />
      <AppButton
        size="xs"
        variant="ghost"
        :disabled="undoStack.length === 0"
        :title="t('capture.undoTitle')"
        @click="undoOp"
      >
        <AppIcon name="undo" :size="13" />
      </AppButton>
      <AppButton
        size="xs"
        variant="ghost"
        :disabled="redoStack.length === 0"
        :title="t('capture.redoTitle')"
        @click="redoOp"
      >
        <AppIcon name="redo" :size="13" />
      </AppButton>

      <i />
      <button type="button" class="palette-toggle" :aria-expanded="paletteOpen"
        :title="t('capture.palette')" @click.stop="togglePalette">
        <span class="swatch" :style="{background: strokeColor}" />
      </button>
      <div class="swatches" :class="{ open: paletteOpen, above: paletteAbove }">
        <button v-for="c in isCustomPickedColor ? [...COLORS, pickedHex] : COLORS"
          :key="c" type="button" class="swatch" :class="{chosen: strokeColor === c}"
          :style="{background: c}" :title="c" @click="strokeColor = c" />
      </div>
    </div>

    <div class="tool-row flex flex-nowrap items-center [&>button]:inline-flex" @wheel.prevent="scrollRow">
      <div class="properties">
        <span v-if="!showSubBar" class="truncate" :title="t('capture.selectionHint')">
          {{ t("capture.selectionHint") }}
        </span>
        <template v-else-if="tool === 'eyedropper'">
          <span class="size-3.5 shrink-0 rounded-sm border border-white/40" :style="{ backgroundColor: strokeColor }" />
          <span class="font-mono text-amber-300">{{ strokeColor }}</span>
          <span class="truncate" :title="t('capture.eyedropperHint')">{{ t("capture.eyedropperHint") }}</span>
        </template>
        <template v-else>
          <span class="size-label">{{ sizeLabel }}</span>
          <button
            v-for="preset in tool === 'text' ? FONT_PRESETS : BRUSH_PRESETS"
            :key="preset" type="button" class="preset"
            :title="`${preset}px`" :aria-pressed="size === preset" @click="size = preset"
          >
            <template v-if="tool === 'text'">{{ preset }}</template>
            <span v-else class="rounded-full bg-white" :style="{
              width: `${Math.max(3, preset)}px`, height: `${Math.max(3, preset)}px`,
            }" />
          </button>
          <input
            v-model.number="size" type="range" :aria-label="sizeLabel" :title="sizeLabel"
            :min="tool === 'text' ? 12 : 1" :max="tool === 'text' ? 64 : 24"
            class="min-w-0 flex-1 accent-[var(--accent)]"
          />
          <span class="w-[4ch] shrink-0 font-mono text-white/80">{{ size }}px</span>
        </template>
      </div>
      <i />
      <span v-if="scrollHint !== undefined" :title="scrollHint || t('scroll.title')">
        <button type="button" class="inline-flex" :aria-label="t('scroll.tool')" :disabled="!!scrollHint || scrollStarting || ocrBusy || qrBusy" @click="emit('startScroll')">
          <AppIcon name="mouse" :size="17" /> <span class="priority-label">{{ t("scroll.tool") }}</span>
        </button>
      </span>
      <button type="button" title="OCR" :disabled="ocrBusy || qrBusy" @click="emit('ocr')">
        <AppIcon name="ocr" :size="17" /> <span class="action-label">{{ ocrBusy ? t("capture.ocrBusy") : "OCR" }}</span>
      </button>
      <button type="button" :title="t('capture.qr')" :disabled="qrBusy || ocrBusy" @click="emit('qr')">
        <AppIcon name="qrcode" :size="16" /> <span class="action-label">{{ qrBusy ? t("capture.qrBusy") : t("capture.qr") }}</span>
      </button>
      <button type="button" :title="t('capture.pin')" @click="emit('finish', 'pin')">
        <AppIcon name="pin" :size="17" /> <span class="action-label">{{ t("capture.pin") }}</span>
      </button>
      <button type="button" :title="t('capture.note')" @click="emit('finish', 'note')">
        <AppIcon name="note" :size="17" /> <span class="action-label">{{ t("capture.note") }}</span>
      </button>
      <i />
      <button type="button" :title="t('capture.saveTitle')" @click="emit('finish', 'save')">
        <AppIcon name="download" :size="17" /> <span class="action-label">{{ t("capture.save") }}</span>
      </button>
      <button type="button" class="apply" :title="t('capture.copyTitle')" @click="emit('finish', 'copy')">
        <AppIcon name="check" :size="17" /> <span class="priority-label">{{ t("capture.copy") }}</span>
      </button>
      <button type="button" class="exit" :title="t('capture.exit')" @click="emit('cancel')">
        <AppIcon name="close" :size="16" />
      </button>
    </div>
  </div>
  <div v-if="scrollError" class="max-w-[calc(100vw-24px)] whitespace-normal break-words rounded-lg bg-black/90 text-amber-300 px-3 py-1 text-xs">{{ scrollError }}</div>
</template>

<style scoped>
.shot-tools {
  position: relative;
  width: min(820px, 100vw - 24px);
  padding: 5px;
  border: 1px solid #ffffff26;
  border-radius: 12px;
  background: #15181df7;
  box-shadow: 0 6px 20px #0004;
}
.tool-row {
  gap: 2px;
  overflow-x: auto;
  scrollbar-width: none;
}
.tool-row + .tool-row {
  border-top: 1px solid #ffffff1c;
  margin-top: 4px;
  padding-top: 4px;
}
.tool-row > * { flex: none; }
.tool-row > i { height: 16px; width: 1px; background: #ffffff26; margin: 0 3px; }
.tool-row > button, .tool-row > span > button {
  align-items: center;
  justify-content: center;
  color: #eceef2;
  font-size: 12px;
  gap: 5px;
  height: 30px;
  min-width: 30px;
  border-radius: 7px;
  padding: 0 7px;
  cursor: pointer;
}
.tool-row > button[aria-pressed] { flex-grow: 1; }
.tool-row > button[aria-pressed=true] { background-color: #459cff38; color: #8bc7ff; }
.tool-row button:disabled { opacity: .36; cursor: default; }
.tool-row button:not(:disabled):hover { background-color: #ffffff1c; }
.tool-row .apply { background-color: var(--accent); color: white; }
.tool-row .apply:not(:disabled):hover { background-color: var(--accent-hover); }
/* Center the close icon between the blue button and the panel edge. */
.exit :deep(svg) { transform: translateX(2px); }
@media (min-width: 845px) {
  /* Allow for the empty space inside the checkmark's viewBox. */
  .tool-row .apply { margin-left: 4px; padding-inline: 6px 8px; }
}
.properties {
  display: flex;
  flex: 1;
  min-width: 88px;
  align-items: center;
  gap: 7px;
  padding: 0 6px;
  font-size: 11px;
  color: #ffffffad;
}
.preset {
  display: grid;
  place-items: center;
  flex: none;
  width: 24px;
  height: 24px;
  border-radius: 5px;
  background: #ffffff1a;
  color: white;
  cursor: pointer;
}
.properties .preset[aria-pressed=true] { background: var(--accent); }
.swatches { display: flex; align-items: center; gap: 5px; padding: 0 3px; }
.swatch { width: 14px; height: 14px; border-radius: 50%; border: 1px solid #ffffff5e; cursor: pointer; }
.swatch.chosen { outline: 1.5px solid white; outline-offset: 1px; }
.tool-row button.palette-toggle { display: none; }
@media (max-width: 844px) {
  .tool-row > button, .tool-row > span > button { padding: 0 4px; }
  .properties { gap: 4px; }
}
@media (max-width: 790px) { .tool-label { display: none; } }
@media (max-width: 770px) { .action-label { display: none; } }
@media (max-width: 650px) { .size-label { display: none; } }
@media (max-width: 590px) { .preset { display: none; } }
@media (max-width: 540px) {
  .tool-row button.palette-toggle { display: inline-flex; }
  .swatches { display: none; }
  .swatches.open {
    display: flex;
    position: absolute;
    right: 0;
    top: calc(100% + 6px);
    background: #1c1f25;
    border: 1px solid #ffffff30;
    box-shadow: 0 4px 16px #0005;
    border-radius: 9px;
    padding: 10px;
    z-index: 1;
  }
  .swatches.above { top: auto; bottom: calc(100% + 6px); }
}
@media (max-width: 480px) {
  .priority-label { display: none; }
  .tool-row { gap: 1px; }
  .tool-row > i { margin: 0 1px; }
  .tool-row > button, .tool-row > span > button { min-width: 25px; padding: 0 3px; }
}
@media (max-width: 360px) {
  .tool-row { gap: 0; }
  .tool-row > button, .tool-row > span > button { min-width: 23px; }
  .properties { padding: 0 2px; }
}
</style>
