<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { api, toMediaUrl } from "@/api/tauri";
import { useI18n } from "@/i18n";
import AppIcon from "@/components/ui/AppIcon.vue";

const props = defineProps<{
  relPath: string;
}>();

const { t } = useI18n();

const rootRef = ref<HTMLDivElement | null>(null);
const opacity = ref(1);
const showMenu = ref(false);
const menuPos = ref({ x: 8, y: 8 });
const ocrPopup = ref("");
const ocrBusy = ref(false);
const ocrCopied = ref(false);
let initialSize: { w: number; h: number } | null = null;
let aspectRatio = 1;
let resizeInFlight = false;
let pendingScaleFactor = 1;

function computeScaledSize(curW: number, factor: number, ratio: number): { w: number; h: number } {
  const safeRatio = Math.max(0.05, Math.min(20, ratio || 1));
  let targetW = curW * factor;
  let targetH = targetW / safeRatio;

  const maxEdge = 2400;
  const maxScale = Math.min(maxEdge / targetW, maxEdge / targetH, 1);
  targetW *= maxScale;
  targetH *= maxScale;

  const minW = 48;
  const minH = 48;
  if (targetW < minW || targetH < minH) {
    const up = Math.max(minW / targetW, minH / targetH);
    if (targetW * up <= maxEdge && targetH * up <= maxEdge) {
      targetW *= up;
      targetH *= up;
    }
  }

  return {
    w: Math.max(24, Math.round(targetW)),
    h: Math.max(24, Math.round(targetH)),
  };
}

async function flushResizeQueue() {
  if (resizeInFlight) return;
  resizeInFlight = true;
  try {
    const win = getCurrentWindow();
    while (Math.abs(pendingScaleFactor - 1) > 0.001) {
      const factor = pendingScaleFactor;
      pendingScaleFactor = 1;
      const inner = await win.innerSize();
      const sf = await win.scaleFactor();
      const curW = inner.width / sf;
      const next = computeScaledSize(curW, factor, aspectRatio);
      await win.setSize(new LogicalSize(next.w, next.h));
    }
  } catch {
    pendingScaleFactor = 1;
  } finally {
    resizeInFlight = false;
  }
}

async function onImageLoad(e: Event) {
  const img = e.target as HTMLImageElement | null;
  if (!img || !img.naturalWidth || !img.naturalHeight) return;
  const natRatio = img.naturalWidth / img.naturalHeight;
  aspectRatio = natRatio;

  try {
    const win = getCurrentWindow();
    const inner = await win.innerSize();
    const sf = await win.scaleFactor();
    const curW = Math.max(24, inner.width / sf);
    const curH = Math.max(24, inner.height / sf);
    const curRatio = curW / curH;

    // Fit window to image aspect ratio if initial window bounds differed noticeably
    if (Math.abs(curRatio - natRatio) / natRatio > 0.02) {
      let fitW = curW;
      let fitH = fitW / natRatio;
      if (fitH > curH) {
        fitH = curH;
        fitW = fitH * natRatio;
      }
      const nextW = Math.max(24, Math.round(fitW));
      const nextH = Math.max(24, Math.round(fitH));
      await win.setSize(new LogicalSize(nextW, nextH));
      initialSize = { w: nextW, h: nextH };
    } else if (!initialSize) {
      initialSize = { w: Math.round(curW), h: Math.round(curH) };
    }
  } catch {
    // ignore
  }
}

function onWheel(e: WheelEvent) {
  e.preventDefault();

  // Alt + Wheel: adjust pin opacity
  if (e.altKey) {
    const delta = e.deltaY < 0 ? 0.08 : -0.08;
    opacity.value = Math.min(1, Math.max(0.2, Number((opacity.value + delta).toFixed(2))));
    return;
  }

  // Ctrl + Wheel (or plain Wheel): coalesce high-speed wheel ticks to avoid SetWindowPos IPC storms
  const step = e.deltaY < 0 ? 1.08 : 0.92;
  pendingScaleFactor = Math.min(2.5, Math.max(0.4, pendingScaleFactor * step));
  void flushResizeQueue();
}

async function resetSize() {
  showMenu.value = false;
  opacity.value = 1;
  if (initialSize) {
    await getCurrentWindow().setSize(new LogicalSize(initialSize.w, initialSize.h));
  }
}

async function closePin() {
  try {
    await api.closePinWindow(props.relPath);
  } catch {
    try {
      await getCurrentWindow().close();
    } catch {
      // ignore
    }
  }
}

async function runOcr() {
  showMenu.value = false;
  ocrCopied.value = false;
  ocrBusy.value = true;
  try {
    const res = await api.runNativeOcrOnFile(props.relPath);
    ocrPopup.value = res.text || t("pin.ocrEmpty");
  } catch (err) {
    ocrPopup.value = t("pin.ocrFailed", { err: String(err) });
  } finally {
    ocrBusy.value = false;
  }
}

async function copyOcrPopup() {
  if (!ocrPopup.value) return;
  await navigator.clipboard?.writeText(ocrPopup.value);
  ocrCopied.value = true;
  window.setTimeout(() => {
    ocrCopied.value = false;
  }, 1500);
}

async function startDrag() {
  showMenu.value = false;
  rootRef.value?.focus();
  await getCurrentWindow().startDragging();
}

function openContextMenu(e: MouseEvent) {
  menuPos.value = {
    x: Math.min(e.clientX, Math.max(8, window.innerWidth - 120)),
    y: Math.min(e.clientY, Math.max(8, window.innerHeight - 110)),
  };
  showMenu.value = true;
}

function onKeyDown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    e.preventDefault();
    if (showMenu.value) {
      showMenu.value = false;
    } else if (ocrPopup.value) {
      ocrPopup.value = "";
    } else {
      void closePin();
    }
  }
}

onMounted(async () => {
  window.addEventListener("keydown", onKeyDown);
  rootRef.value?.focus();
  try {
    const win = getCurrentWindow();
    const inner = await win.innerSize();
    const sf = await win.scaleFactor();
    const w = Math.max(24, Math.round(inner.width / sf));
    const h = Math.max(24, Math.round(inner.height / sf));
    initialSize = { w, h };
    aspectRatio = w / h;
  } catch {
    // ignore
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown);
});
</script>

<template>
  <div
    ref="rootRef"
    tabindex="0"
    class="w-full h-full relative overflow-hidden bg-transparent group cursor-move select-none outline-none flex items-center justify-center"
    :style="{ opacity }"
    @mousedown.left="startDrag"
    @wheel.prevent="onWheel"
    @contextmenu.prevent="openContextMenu"
  >
    <img
      :src="toMediaUrl(props.relPath)"
      draggable="false"
      class="w-full h-full object-contain pointer-events-none block"
      @load="onImageLoad"
    />
    <div class="pointer-events-none absolute inset-0 border border-[var(--accent)]/60" />

    <!-- Minimal hover controls top-right -->
    <div
      class="absolute top-1.5 right-1.5 flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity"
      @mousedown.stop
    >
      <button
        type="button"
        :disabled="ocrBusy"
        :title="t('pin.ocrTitle')"
        class="p-1 rounded bg-black/70 text-white hover:bg-[var(--accent)] cursor-pointer disabled:opacity-50"
        @click="runOcr"
      >
        <AppIcon name="ocr" :size="12" />
      </button>
      <button
        type="button"
        :title="t('pin.closeTitle')"
        class="p-1 rounded bg-black/70 text-white hover:bg-red-500 cursor-pointer"
        @click="closePin"
      >
        <AppIcon name="close" :size="12" />
      </button>
    </div>

    <!-- Snipaste-style compact right-click menu -->
    <div
      v-if="showMenu"
      class="fixed z-40 min-w-[110px] py-1 rounded-lg bg-[#14161b]/95 border border-white/15 shadow-2xl text-xs text-white"
      :style="{ left: `${menuPos.x}px`, top: `${menuPos.y}px` }"
      @mousedown.stop
    >
      <button
        type="button"
        class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
        @click="runOcr"
      >
        {{ ocrBusy ? t("pin.ocrBusy") : t("pin.ocrTitle") }}
      </button>
      <button
        type="button"
        class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
        @click="resetSize"
      >
        {{ t("pin.resetSize") }}
      </button>
      <div class="my-0.5 border-t border-white/10" />
      <button
        type="button"
        class="w-full px-3 py-1.5 text-left text-red-400 hover:bg-white/10 cursor-pointer"
        @click="closePin"
      >
        {{ t("pin.closeEsc") }}
      </button>
    </div>

    <!-- OCR result drawer -->
    <div
      v-if="ocrPopup"
      class="absolute inset-x-2 bottom-2 p-2 rounded bg-[#14161b]/95 border border-white/15 text-[11px] text-white max-h-[60%] overflow-y-auto selectable"
      @mousedown.stop
    >
      <div class="flex items-center justify-between mb-1 text-[var(--accent)]">
        <span>{{ t("pin.ocrHeader") }}</span>
        <div class="flex items-center gap-2">
          <button type="button" class="underline cursor-pointer" @click="copyOcrPopup">
            {{ ocrCopied ? t("common.copied") : t("common.copy") }}
          </button>
          <button type="button" class="cursor-pointer" @click="ocrPopup = ''">×</button>
        </div>
      </div>
      <div class="whitespace-pre-wrap">{{ ocrPopup }}</div>
    </div>
  </div>
</template>
