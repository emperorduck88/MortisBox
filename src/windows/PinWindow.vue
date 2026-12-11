<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { save as saveFileDialog } from "@tauri-apps/plugin-dialog";
import { api, toMediaUrl } from "@/api/tauri";
import { useI18n } from "@/i18n";
import AppIcon from "@/components/ui/AppIcon.vue";

const props = defineProps<{
  relPath: string;
  textKey?: string;
}>();

const { t } = useI18n();

const isTextMode = computed(() => Boolean(props.textKey && !props.relPath));

const rootRef = ref<HTMLDivElement | null>(null);
const imgRef = ref<HTMLImageElement | null>(null);
const pinnedText = ref("");
const textFontSize = ref(13.5);
const opacity = ref(1);
const rotation = ref(0); // 0 | 90 | 180 | 270
const flipH = ref(false);
const showMenu = ref(false);
const menuPos = ref({ x: 8, y: 8 });
const ocrPopup = ref("");
const popupMode = ref<"ocr" | "qr">("ocr");
const popupUrl = ref<string | null>(null);
const ocrBusy = ref(false);
const qrBusy = ref(false);
const ocrCopied = ref(false);
const statusToast = ref("");
let statusTimer: number | null = null;

let initialSize: { w: number; h: number } | null = null;
let initialAspectRatio = 1;
let aspectRatio = 1;
let resizeInFlight = false;
let pendingScaleFactor = 1;

const isQuarterTurn = computed(() => rotation.value % 180 !== 0);

const imageStyle = computed(() => {
  const tf = `rotate(${rotation.value}deg) scaleX(${flipH.value ? -1 : 1})`;
  if (isQuarterTurn.value) {
    return {
      width: "100vh",
      height: "100vw",
      maxWidth: "none",
      maxHeight: "none",
      transform: tf,
    };
  }
  return {
    width: "100%",
    height: "100%",
    transform: tf,
  };
});

function showBriefStatus(msg: string) {
  statusToast.value = msg;
  if (statusTimer) window.clearTimeout(statusTimer);
  statusTimer = window.setTimeout(() => {
    statusToast.value = "";
    statusTimer = null;
  }, 1600);
}

function computeScaledSize(curW: number, factor: number, ratio: number): { w: number; h: number } {
  const safeRatio = Math.max(0.05, Math.min(20, ratio || 1));
  let targetW = curW * factor;
  let targetH = targetW / safeRatio;

  const maxEdge = 2400;
  const maxScale = Math.min(maxEdge / targetW, maxEdge / targetH, 1);
  targetW *= maxScale;
  targetH *= maxScale;

  const minW = isTextMode.value ? 160 : 48;
  const minH = isTextMode.value ? 80 : 48;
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
  initialAspectRatio = natRatio;
  aspectRatio = natRatio;

  try {
    const win = getCurrentWindow();
    const inner = await win.innerSize();
    const sf = await win.scaleFactor();
    const curW = Math.max(24, inner.width / sf);
    const curH = Math.max(24, inner.height / sf);
    const curRatio = curW / curH;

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

function renderTransformedPngBase64(): string | null {
  const img = imgRef.value;
  if (!img || !img.naturalWidth || !img.naturalHeight) return null;
  const nw = img.naturalWidth;
  const nh = img.naturalHeight;
  const quarter = rotation.value % 180 !== 0;
  const outW = quarter ? nh : nw;
  const outH = quarter ? nw : nh;

  const canvas = document.createElement("canvas");
  canvas.width = outW;
  canvas.height = outH;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;

  ctx.translate(outW / 2, outH / 2);
  ctx.rotate((rotation.value * Math.PI) / 180);
  if (flipH.value) {
    ctx.scale(-1, 1);
  }
  ctx.drawImage(img, -nw / 2, -nh / 2, nw, nh);
  const dataUrl = canvas.toDataURL("image/png");
  return dataUrl.replace(/^data:image\/png;base64,/, "");
}

async function copyImage() {
  showMenu.value = false;
  const b64 = renderTransformedPngBase64();
  if (!b64) return;
  try {
    await api.copyImageBase64ToClipboard(b64);
    showBriefStatus(t("pin.copiedToast"));
  } catch (err) {
    showBriefStatus(t("pin.opFailed", { err: String(err) }));
  }
}

async function saveImageAs() {
  showMenu.value = false;
  const b64 = renderTransformedPngBase64();
  if (!b64) return;
  try {
    const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
    const dest = await saveFileDialog({
      defaultPath: `mortisbox-pin-${stamp}.png`,
      filters: [
        { name: "PNG Image", extensions: ["png"] },
        { name: "JPEG Image", extensions: ["jpg", "jpeg"] },
        { name: "WebP Image", extensions: ["webp"] },
      ],
    });
    if (!dest) return;
    await api.saveImageBase64ToPath(b64, dest);
    showBriefStatus(t("pin.savedToast"));
  } catch (err) {
    showBriefStatus(t("pin.opFailed", { err: String(err) }));
  }
}

async function rotate90() {
  showMenu.value = false;
  rotation.value = (rotation.value + 90) % 360;
  aspectRatio = 1 / (aspectRatio || 1);
  try {
    const win = getCurrentWindow();
    const inner = await win.innerSize();
    const sf = await win.scaleFactor();
    const curW = Math.max(24, Math.round(inner.width / sf));
    const curH = Math.max(24, Math.round(inner.height / sf));
    await win.setSize(new LogicalSize(curH, curW));
  } catch {
    // ignore
  }
}

function flipHorizontal() {
  showMenu.value = false;
  flipH.value = !flipH.value;
}

async function copyPinnedText() {
  showMenu.value = false;
  if (!pinnedText.value) return;
  try {
    await navigator.clipboard?.writeText(pinnedText.value);
    showBriefStatus(t("pin.copiedToast"));
  } catch (err) {
    showBriefStatus(t("pin.opFailed", { err: String(err) }));
  }
}

function onWheel(e: WheelEvent) {
  if (isTextMode.value && !e.altKey && !e.ctrlKey && !e.metaKey) {
    // Allow normal vertical scrolling inside long text pins
    return;
  }
  e.preventDefault();

  // Alt + Wheel: adjust pin opacity
  if (e.altKey) {
    const delta = e.deltaY < 0 ? 0.08 : -0.08;
    opacity.value = Math.min(1, Math.max(0.2, Number((opacity.value + delta).toFixed(2))));
    return;
  }

  if (isTextMode.value && (e.ctrlKey || e.metaKey)) {
    const delta = e.deltaY < 0 ? 1 : -1;
    textFontSize.value = Math.min(28, Math.max(10, textFontSize.value + delta));
    return;
  }

  // Plain or Ctrl+Wheel on image pin: coalesce high-speed wheel ticks
  const step = e.deltaY < 0 ? 1.08 : 0.92;
  pendingScaleFactor = Math.min(2.5, Math.max(0.4, pendingScaleFactor * step));
  void flushResizeQueue();
}

async function resetSize() {
  showMenu.value = false;
  opacity.value = 1;
  rotation.value = 0;
  flipH.value = false;
  textFontSize.value = 13.5;
  aspectRatio = initialAspectRatio;
  if (initialSize) {
    await getCurrentWindow().setSize(new LogicalSize(initialSize.w, initialSize.h));
  }
}

async function closePin() {
  try {
    await api.closePinWindow(props.relPath, props.textKey);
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
  popupMode.value = "ocr";
  popupUrl.value = null;
  ocrBusy.value = true;
  try {
    let res;
    if (rotation.value !== 0 || flipH.value) {
      const b64 = renderTransformedPngBase64();
      res = b64
        ? await api.runNativeOcrOnBase64(b64)
        : await api.runNativeOcrOnFile(props.relPath);
    } else {
      res = await api.runNativeOcrOnFile(props.relPath);
    }
    ocrPopup.value = res.text || t("pin.ocrEmpty");
  } catch (err) {
    ocrPopup.value = t("pin.ocrFailed", { err: String(err) });
  } finally {
    ocrBusy.value = false;
  }
}

async function runQrScan() {
  showMenu.value = false;
  ocrCopied.value = false;
  popupMode.value = "qr";
  popupUrl.value = null;
  qrBusy.value = true;
  try {
    let res;
    if (rotation.value !== 0 || flipH.value) {
      const b64 = renderTransformedPngBase64();
      res = b64
        ? await api.decodeQrFromBase64(b64)
        : await api.decodeQrFromFile(props.relPath);
    } else {
      res = await api.decodeQrFromFile(props.relPath);
    }
    popupUrl.value = res.url ?? null;
    ocrPopup.value = res.text || t("pin.qrEmpty");
  } catch (err) {
    ocrPopup.value = t("pin.qrFailed", { err: String(err) });
  } finally {
    qrBusy.value = false;
  }
}

async function openPopupUrl() {
  if (!popupUrl.value) return;
  try {
    await api.openUrlInBrowser(popupUrl.value);
  } catch (err) {
    showBriefStatus(t("pin.opFailed", { err: String(err) }));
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
  const menuW = 148;
  const menuH = isTextMode.value ? 115 : 262;
  menuPos.value = {
    x: Math.min(e.clientX, Math.max(6, window.innerWidth - menuW)),
    y: Math.min(e.clientY, Math.max(6, window.innerHeight - menuH)),
  };
  showMenu.value = true;
}

function onKeyDown(e: KeyboardEvent) {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c") {
    const selText = window.getSelection?.()?.toString();
    if (selText && selText.length > 0) return;
    e.preventDefault();
    if (isTextMode.value) {
      void copyPinnedText();
    } else {
      void copyImage();
    }
    return;
  }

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

  if (isTextMode.value && props.textKey) {
    try {
      pinnedText.value = (await api.getPinText(props.textKey)) ?? "";
    } catch {
      pinnedText.value = "";
    }
  }

  try {
    const win = getCurrentWindow();
    const inner = await win.innerSize();
    const sf = await win.scaleFactor();
    const w = Math.max(24, Math.round(inner.width / sf));
    const h = Math.max(24, Math.round(inner.height / sf));
    initialSize = { w, h };
    initialAspectRatio = w / h;
    aspectRatio = w / h;
  } catch {
    // ignore
  }
});

onBeforeUnmount(() => {
  if (statusTimer) window.clearTimeout(statusTimer);
  window.removeEventListener("keydown", onKeyDown);
});
</script>

<template>
  <div
    ref="rootRef"
    tabindex="0"
    class="w-full h-full relative overflow-hidden group select-none outline-none flex items-center justify-center"
    :class="isTextMode ? 'bg-[#161922]/95 rounded-xl' : 'bg-transparent cursor-move'"
    :style="{ opacity }"
    @mousedown.left="!isTextMode ? startDrag() : undefined"
    @wheel="onWheel"
    @contextmenu.prevent="openContextMenu"
  >
    <!-- Text Pin Mode -->
    <div v-if="isTextMode" class="w-full h-full flex flex-col text-white">
      <div
        class="h-8 px-2.5 flex items-center justify-between border-b border-white/10 cursor-move shrink-0"
        @mousedown.left="startDrag"
      >
        <div class="flex items-center gap-1.5 text-[11.5px] text-white/75 font-medium">
          <AppIcon name="pin" :size="12" class="text-[var(--accent)]" />
          <span>{{ t("pin.textPinHeader") }}</span>
        </div>
        <div class="flex items-center gap-1" @mousedown.stop>
          <button
            type="button"
            :title="t('pin.copyText')"
            class="p-1 rounded bg-white/10 text-white hover:bg-[var(--accent)] cursor-pointer"
            @click="copyPinnedText"
          >
            <AppIcon name="copy" :size="12" />
          </button>
          <button
            type="button"
            :title="t('pin.closeTitle')"
            class="p-1 rounded bg-white/10 text-white hover:bg-red-500 cursor-pointer"
            @click="closePin"
          >
            <AppIcon name="close" :size="12" />
          </button>
        </div>
      </div>
      <div
        class="flex-1 overflow-y-auto p-3 whitespace-pre-wrap break-words selectable leading-relaxed text-white/95"
        :style="{ fontSize: `${textFontSize}px` }"
        @mousedown.stop
      >
        {{ pinnedText }}
      </div>
    </div>

    <!-- Image Pin Mode -->
    <template v-else>
      <img
        ref="imgRef"
        :src="toMediaUrl(props.relPath)"
        crossorigin="anonymous"
        draggable="false"
        class="object-contain pointer-events-none block transition-transform duration-150"
        :style="imageStyle"
        @load="onImageLoad"
      />

      <!-- Minimal hover controls top-right -->
      <div
        class="absolute top-1.5 right-1.5 flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity"
        @mousedown.stop
      >
        <button
          type="button"
          :title="t('pin.copyImage')"
          class="p-1 rounded bg-black/70 text-white hover:bg-[var(--accent)] cursor-pointer"
          @click="copyImage"
        >
          <AppIcon name="copy" :size="12" />
        </button>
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
    </template>

    <div
      class="pointer-events-none absolute inset-0 border border-[var(--accent)]/60"
      :class="isTextMode ? 'rounded-xl' : ''"
    />

    <!-- Brief feedback toast pill -->
    <div
      v-if="statusToast"
      class="pointer-events-none absolute bottom-2 left-1/2 -translate-x-1/2 px-2.5 py-1 rounded-full bg-black/85 border border-white/15 text-[11px] text-white shadow-lg whitespace-nowrap z-50"
    >
      {{ statusToast }}
    </div>

    <!-- Snipaste-style compact right-click menu -->
    <div
      v-if="showMenu"
      class="fixed z-40 min-w-[140px] py-1 rounded-lg bg-[#14161b]/95 border border-white/15 shadow-2xl text-xs text-white"
      :style="{ left: `${menuPos.x}px`, top: `${menuPos.y}px` }"
      @mousedown.stop
    >
      <template v-if="isTextMode">
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer flex items-center gap-2"
          @click="copyPinnedText"
        >
          <AppIcon name="copy" :size="12" /> {{ t("pin.copyText") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="resetSize"
        >
          {{ t("pin.resetSize") }}
        </button>
      </template>

      <template v-else>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer flex items-center gap-2"
          @click="copyImage"
        >
          <AppIcon name="copy" :size="12" /> {{ t("pin.copyImage") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer flex items-center gap-2"
          @click="saveImageAs"
        >
          <AppIcon name="download" :size="12" /> {{ t("pin.saveAs") }}
        </button>
        <div class="my-0.5 border-t border-white/10" />
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer flex items-center gap-2"
          @click="rotate90"
        >
          <AppIcon name="rotate-cw" :size="12" /> {{ t("pin.rotate90") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer flex items-center gap-2"
          @click="flipHorizontal"
        >
          <AppIcon name="flip-h" :size="12" /> {{ t("pin.flipH") }}
        </button>
        <div class="my-0.5 border-t border-white/10" />
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer flex items-center gap-2"
          @click="runOcr"
        >
          <AppIcon name="ocr" :size="12" /> {{ ocrBusy ? t("pin.ocrBusy") : t("pin.ocrTitle") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer flex items-center gap-2"
          @click="runQrScan"
        >
          <AppIcon name="qrcode" :size="12" /> {{ qrBusy ? t("pin.ocrBusy") : t("pin.qrTitle") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-white/10 cursor-pointer"
          @click="resetSize"
        >
          {{ t("pin.resetSize") }}
        </button>
      </template>

      <div class="my-0.5 border-t border-white/10" />
      <button
        type="button"
        class="w-full px-3 py-1.5 text-left text-red-400 hover:bg-white/10 cursor-pointer"
        @click="closePin"
      >
        {{ t("pin.closeEsc") }}
      </button>
    </div>

    <!-- OCR / QR result drawer -->
    <div
      v-if="ocrPopup"
      class="absolute inset-x-2 bottom-2 p-2 rounded bg-[#14161b]/95 border border-white/15 text-[11px] text-white max-h-[60%] overflow-y-auto selectable"
      @mousedown.stop
    >
      <div class="flex items-center justify-between mb-1 text-[var(--accent)]">
        <span>{{ popupMode === "qr" ? t("pin.qrHeader") : t("pin.ocrHeader") }}</span>
        <div class="flex items-center gap-2">
          <button
            v-if="popupUrl"
            type="button"
            class="underline cursor-pointer"
            @click="openPopupUrl"
          >
            {{ t("main.openLink") }}
          </button>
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
