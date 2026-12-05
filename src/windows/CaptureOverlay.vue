<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { api, safeListen, toMediaUrl } from "@/api/tauri";
import { useI18n } from "@/i18n";
import type { CaptureSessionPayload } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";

const props = defineProps<{ sessionId: string }>();
const { t } = useI18n();

type ToolMode = "select" | "rect" | "arrow" | "pen" | "mosaic" | "text" | "eyedropper";

interface DrawOp {
  tool: Exclude<ToolMode, "select" | "eyedropper">;
  color: string;
  lineWidth: number;
  fontSize?: number;
  points: Array<{ x: number; y: number }>;
  text?: string;
}

const session = ref<CaptureSessionPayload | null>(null);
const activeSessionId = ref(props.sessionId);
const bgImage = ref<HTMLImageElement | null>(null);
const canvasRef = ref<HTMLCanvasElement | null>(null);
const toolbarRef = ref<HTMLDivElement | null>(null);
const toolbarWidth = ref(760);
let unlistenStart: (() => void) | null = null;
let unlistenReset: (() => void) | null = null;

const sel = ref<{ x: number; y: number; w: number; h: number } | null>(null);
const draggingSel = ref(false);
const selAnchor = ref({ x: 0, y: 0 });

const tool = ref<ToolMode>("select");
const strokeColor = ref("#ef4444");
const brushSize = ref(3);
const fontSize = ref(18);
const ops = ref<DrawOp[]>([]);
const activeOp = ref<DrawOp | null>(null);
const pickedHex = ref("");
const ocrText = ref("");
const ocrBusy = ref(false);
const ocrCopied = ref(false);
const textDraft = ref<{ x: number; y: number; value: string } | null>(null);
const textInputRef = ref<HTMLInputElement | null>(null);
let textDraftOpenedAt = 0;

const COLORS = ["#ef4444", "#f59e0b", "#22c55e", "#3b82f6", "#ffffff", "#111827"];
const BRUSH_PRESETS = [2, 4, 8, 14];
const FONT_PRESETS = [14, 18, 24, 32];

const isRegionMode = computed(() => session.value?.mode === "region");

const showSubBar = computed(
  () =>
    !isRegionMode.value &&
    ["rect", "arrow", "pen", "mosaic", "text", "eyedropper"].includes(tool.value)
);

const isCustomPickedColor = computed(
  () => Boolean(pickedHex.value) && !COLORS.includes(pickedHex.value)
);

const nativeCropSize = computed(() => {
  if (!sel.value) return { w: 0, h: 0 };
  const scaleX = (bgImage.value?.naturalWidth || window.innerWidth) / window.innerWidth;
  const scaleY = (bgImage.value?.naturalHeight || window.innerHeight) / window.innerHeight;
  const rawW = Math.round(sel.value.w * scaleX);
  const rawH = Math.round(sel.value.h * scaleY);
  if (isRegionMode.value) {
    return {
      w: Math.max(32, Math.floor(rawW / 2) * 2),
      h: Math.max(32, Math.floor(rawH / 2) * 2),
    };
  }
  return { w: rawW, h: rawH };
});

function measureToolbarWidth() {
  void nextTick(() => {
    const el = toolbarRef.value;
    if (el && el.offsetWidth > 0) {
      toolbarWidth.value = el.offsetWidth;
    }
  });
}

const toolbarPos = computed(() => {
  if (!sel.value) return { left: "0px", top: "0px" };
  const margin = 12;
  const maxW = Math.min(toolbarWidth.value, window.innerWidth - margin * 2);
  const left = Math.min(
    Math.max(margin, sel.value.x),
    Math.max(margin, window.innerWidth - maxW - margin)
  );
  const estHeight = showSubBar.value ? 88 : 48;
  const below = sel.value.y + sel.value.h + 10;
  const top =
    below + estHeight < window.innerHeight
      ? below
      : Math.max(margin, sel.value.y - estHeight - 6);
  return { left: `${left}px`, top: `${top}px` };
});

function renderCanvas() {
  const canvas = canvasRef.value;
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  const dpr = window.devicePixelRatio || 1;
  const cssW = window.innerWidth;
  const cssH = window.innerHeight;
  canvas.width = Math.round(cssW * dpr);
  canvas.height = Math.round(cssH * dpr);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

  ctx.clearRect(0, 0, cssW, cssH);

  const img = bgImage.value;
  if (img) {
    ctx.drawImage(img, 0, 0, cssW, cssH);
  }

  // Light-black dim mask covering the entire frozen screen
  ctx.fillStyle = "rgba(0, 0, 0, 0.38)";
  ctx.fillRect(0, 0, cssW, cssH);

  if (sel.value && sel.value.w > 2 && sel.value.h > 2) {
    const { x, y, w, h } = sel.value;
    ctx.save();
    ctx.beginPath();
    ctx.rect(x, y, w, h);
    ctx.clip();
    if (img) {
      ctx.drawImage(img, 0, 0, cssW, cssH);
    } else {
      ctx.clearRect(x, y, w, h);
    }

    // Draw annotations inside selection
    const allOps = activeOp.value ? [...ops.value, activeOp.value] : ops.value;
    for (const op of allOps) {
      drawOperation(ctx, op);
    }
    ctx.restore();

    // Crisp selection border + 4 corner handles
    ctx.strokeStyle = isRegionMode.value ? "#ef4444" : "#5e6ad2";
    ctx.lineWidth = isRegionMode.value ? 1.5 : 2;
    ctx.strokeRect(x, y, w, h);

    ctx.fillStyle = "#ffffff";
    const corners = [
      [x, y],
      [x + w, y],
      [x, y + h],
      [x + w, y + h],
    ];
    for (const [cx, cy] of corners) {
      ctx.fillRect(cx - 3, cy - 3, 6, 6);
      ctx.strokeRect(cx - 3, cy - 3, 6, 6);
    }
  }
}

function drawOperation(ctx: CanvasRenderingContext2D, op: DrawOp) {
  if (op.points.length === 0) return;
  const p0 = op.points[0];
  const pLast = op.points[op.points.length - 1];
  ctx.save();
  ctx.strokeStyle = op.color;
  ctx.fillStyle = op.color;
  ctx.lineWidth = op.lineWidth;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";

  if (op.tool === "rect") {
    ctx.strokeRect(p0.x, p0.y, pLast.x - p0.x, pLast.y - p0.y);
  } else if (op.tool === "arrow") {
    const dx = pLast.x - p0.x;
    const dy = pLast.y - p0.y;
    const angle = Math.atan2(dy, dx);
    const head = Math.max(10, op.lineWidth * 3.8);
    ctx.beginPath();
    ctx.moveTo(p0.x, p0.y);
    ctx.lineTo(pLast.x, pLast.y);
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(pLast.x, pLast.y);
    ctx.lineTo(
      pLast.x - head * Math.cos(angle - Math.PI / 6),
      pLast.y - head * Math.sin(angle - Math.PI / 6)
    );
    ctx.lineTo(
      pLast.x - head * Math.cos(angle + Math.PI / 6),
      pLast.y - head * Math.sin(angle + Math.PI / 6)
    );
    ctx.closePath();
    ctx.fill();
  } else if (op.tool === "pen") {
    ctx.beginPath();
    ctx.moveTo(p0.x, p0.y);
    for (let i = 1; i < op.points.length; i++) {
      ctx.lineTo(op.points[i].x, op.points[i].y);
    }
    ctx.stroke();
  } else if (op.tool === "mosaic") {
    // Lightweight pixelation block stamp scaled by brush thickness
    const size = Math.max(8, Math.round(op.lineWidth * 3));
    ctx.fillStyle = "rgba(30, 30, 35, 0.85)";
    for (const pt of op.points) {
      const gx = Math.floor(pt.x / size) * size;
      const gy = Math.floor(pt.y / size) * size;
      ctx.fillRect(gx, gy, size, size);
      ctx.fillStyle = "rgba(180, 185, 195, 0.55)";
      ctx.fillRect(gx + 2, gy + 2, Math.max(2, size - 4), Math.max(2, size - 4));
      ctx.fillStyle = "rgba(30, 30, 35, 0.85)";
    }
  } else if (op.tool === "text" && op.text) {
    const fz = op.fontSize || 18;
    ctx.font = `600 ${fz}px -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif`;
    ctx.fillText(op.text, p0.x, p0.y);
  }
  ctx.restore();
}

function onPointerDown(e: PointerEvent) {
  if (e.button !== 0) return;
  const x = e.clientX;
  const y = e.clientY;

  if (tool.value === "eyedropper") {
    pickColorAt(x, y);
    return;
  }

  if (tool.value === "text" && sel.value) {
    e.preventDefault();
    if (textDraft.value) {
      commitTextAnnotation();
    }
    textDraftOpenedAt = performance.now();
    textDraft.value = { x, y, value: "" };
    void nextTick(() => {
      window.requestAnimationFrame(() => {
        textInputRef.value?.focus();
      });
    });
    return;
  }

  if (isRegionMode.value || tool.value === "select" || !sel.value) {
    draggingSel.value = true;
    selAnchor.value = { x, y };
    sel.value = { x, y, w: 0, h: 0 };
    ops.value = [];
    renderCanvas();
    return;
  }

  activeOp.value = {
    tool: tool.value,
    color: strokeColor.value,
    lineWidth: brushSize.value,
    points: [{ x, y }],
  };
}

function onPointerMove(e: PointerEvent) {
  const x = e.clientX;
  const y = e.clientY;
  if (draggingSel.value) {
    sel.value = {
      x: Math.min(selAnchor.value.x, x),
      y: Math.min(selAnchor.value.y, y),
      w: Math.abs(x - selAnchor.value.x),
      h: Math.abs(y - selAnchor.value.y),
    };
    renderCanvas();
  } else if (activeOp.value) {
    activeOp.value.points.push({ x, y });
    renderCanvas();
  }
}

function onPointerUp() {
  if (draggingSel.value) {
    draggingSel.value = false;
    renderCanvas();
    measureToolbarWidth();
  } else if (activeOp.value) {
    ops.value.push(activeOp.value);
    activeOp.value = null;
    renderCanvas();
  }
}

function commitTextAnnotation() {
  if (textDraft.value && textDraft.value.value.trim()) {
    ops.value.push({
      tool: "text",
      color: strokeColor.value,
      lineWidth: 2,
      fontSize: fontSize.value,
      points: [{ x: textDraft.value.x, y: textDraft.value.y }],
      text: textDraft.value.value.trim(),
    });
  }
  textDraft.value = null;
  renderCanvas();
}

function pickColorAt(x: number, y: number) {
  let px: Uint8ClampedArray | null = null;
  const img = bgImage.value;
  if (img) {
    // Sample directly from original un-dimmed frozen image for exact true color
    const sx = Math.min(
      img.naturalWidth - 1,
      Math.max(0, Math.round((x * img.naturalWidth) / window.innerWidth))
    );
    const sy = Math.min(
      img.naturalHeight - 1,
      Math.max(0, Math.round((y * img.naturalHeight) / window.innerHeight))
    );
    const probe = document.createElement("canvas");
    probe.width = 1;
    probe.height = 1;
    const pctx = probe.getContext("2d");
    if (pctx) {
      pctx.drawImage(img, sx, sy, 1, 1, 0, 0, 1, 1);
      px = pctx.getImageData(0, 0, 1, 1).data;
    }
  }
  if (!px) {
    const canvas = canvasRef.value;
    const ctx = canvas?.getContext("2d");
    if (!ctx) return;
    const dpr = window.devicePixelRatio || 1;
    px = ctx.getImageData(Math.round(x * dpr), Math.round(y * dpr), 1, 1).data;
  }
  const hex =
    "#" +
    [px[0], px[1], px[2]]
      .map((n) => n.toString(16).padStart(2, "0"))
      .join("")
      .toUpperCase();
  pickedHex.value = hex;
  // Automatically apply picked color as the active color for pen/rect/arrow/text
  strokeColor.value = hex;
  measureToolbarWidth();
  void navigator.clipboard?.writeText(hex);
}

/**
 * Render cropped selection at native display resolution (with annotations scaled cleanly).
 */
function exportSelectionNativePng(): { pngBase64: string; width: number; height: number } | null {
  const img = bgImage.value;
  if (!img || !sel.value || sel.value.w < 4 || sel.value.h < 4) return null;
  const scaleX = img.naturalWidth / window.innerWidth;
  const scaleY = img.naturalHeight / window.innerHeight;
  const sx = Math.round(sel.value.x * scaleX);
  const sy = Math.round(sel.value.y * scaleY);
  const sw = Math.max(1, Math.round(sel.value.w * scaleX));
  const sh = Math.max(1, Math.round(sel.value.h * scaleY));

  const out = document.createElement("canvas");
  out.width = sw;
  out.height = sh;
  const ctx = out.getContext("2d");
  if (!ctx) return null;

  ctx.drawImage(img, sx, sy, sw, sh, 0, 0, sw, sh);
  ctx.save();
  ctx.scale(scaleX, scaleY);
  ctx.translate(-sel.value.x, -sel.value.y);
  for (const op of ops.value) {
    drawOperation(ctx, op);
  }
  ctx.restore();

  const dataUrl = out.toDataURL("image/png");
  return {
    pngBase64: dataUrl.replace(/^data:image\/png;base64,/, ""),
    width: sw,
    height: sh,
  };
}

async function confirmRegionSelection() {
  if (!sel.value || sel.value.w < 16 || sel.value.h < 16) return;
  const img = bgImage.value;
  const natW = img?.naturalWidth || session.value?.width || window.innerWidth;
  const natH = img?.naturalHeight || session.value?.height || window.innerHeight;
  const scaleX = natW / window.innerWidth;
  const scaleY = natH / window.innerHeight;

  const relX = Math.max(0, Math.round(sel.value.x * scaleX));
  const relY = Math.max(0, Math.round(sel.value.y * scaleY));
  const maxW = Math.max(32, natW - relX);
  const maxH = Math.max(32, natH - relY);
  const physW = Math.min(maxW, Math.max(32, Math.floor((sel.value.w * scaleX) / 2) * 2));
  const physH = Math.min(maxH, Math.max(32, Math.floor((sel.value.h * scaleY) / 2) * 2));

  try {
    await api.confirmRecordingRegion(activeSessionId.value, {
      x: (session.value?.displayX || 0) + relX,
      y: (session.value?.displayY || 0) + relY,
      width: Math.floor(physW / 2) * 2,
      height: Math.floor(physH / 2) * 2,
    });
  } catch {
    await cancelCapture();
  }
}

function resetRegionSelection() {
  sel.value = null;
  draggingSel.value = false;
  renderCanvas();
}

async function finishAction(action: "copy" | "save" | "pin" | "note") {
  const crop = exportSelectionNativePng();
  if (!crop || !sel.value) return;
  const sf = session.value?.scaleFactor || 1;
  const originX = (session.value?.displayX || 0) / sf;
  const originY = (session.value?.displayY || 0) / sf;
  try {
    await api.saveScreenshotCrop({
      sessionId: activeSessionId.value,
      pngBase64: crop.pngBase64,
      width: crop.width,
      height: crop.height,
      action,
      pinX: originX + sel.value.x,
      pinY: originY + sel.value.y,
      logicalWidth: sel.value.w,
      logicalHeight: sel.value.h,
    });
  } catch {
    await cancelCapture();
  }
}

async function runOcr() {
  const crop = exportSelectionNativePng();
  if (!crop) return;
  ocrBusy.value = true;
  ocrCopied.value = false;
  try {
    const res = await api.runNativeOcrOnBase64(crop.pngBase64);
    ocrText.value = res.text || t("capture.ocrEmpty");
  } catch (err) {
    ocrText.value = t("capture.ocrFailed", { err: String(err) });
  } finally {
    ocrBusy.value = false;
  }
}

async function copyOcrText() {
  if (!ocrText.value) return;
  await navigator.clipboard?.writeText(ocrText.value);
  ocrCopied.value = true;
  window.setTimeout(() => {
    ocrCopied.value = false;
  }, 1500);
}

async function cancelCapture() {
  try {
    await api.closeCaptureSession(activeSessionId.value);
  } catch {
    resetOverlayState();
  }
}

function onTextInputBlur() {
  if (performance.now() - textDraftOpenedAt < 200) {
    textInputRef.value?.focus();
    return;
  }
  commitTextAnnotation();
}

function onTextInputEnter(e: KeyboardEvent) {
  if (e.isComposing) return;
  commitTextAnnotation();
}

function cancelTextDraft() {
  textDraft.value = null;
  renderCanvas();
}

function onKeyDown(e: KeyboardEvent) {
  if (e.isComposing) return;
  const targetTag = (e.target as HTMLElement | null)?.tagName;
  if (targetTag === "INPUT" || targetTag === "TEXTAREA") return;

  const isMod = (e.ctrlKey || e.metaKey) && !e.altKey;
  const keyLower = e.key.toLowerCase();

  if (isMod && !e.shiftKey && keyLower === "c") {
    // Allow native copy when the user highlighted OCR result text
    const selectedText = window.getSelection?.()?.toString();
    if (selectedText && selectedText.length > 0) return;
    if (!isRegionMode.value && !textDraft.value && sel.value && sel.value.w > 4) {
      e.preventDefault();
      void finishAction("copy");
    }
    return;
  }

  if (isMod && !e.shiftKey && keyLower === "s") {
    if (!isRegionMode.value && !textDraft.value && sel.value && sel.value.w > 4) {
      e.preventDefault();
      void finishAction("save");
    }
    return;
  }

  if (e.key === "Escape") {
    if (textDraft.value) {
      cancelTextDraft();
    } else if (ocrText.value) {
      ocrText.value = "";
    } else {
      void cancelCapture();
    }
  } else if (e.key === "Enter" && !textDraft.value && sel.value && sel.value.w > 4) {
    if (isRegionMode.value) {
      void confirmRegionSelection();
    } else {
      void finishAction("copy");
    }
  }
}

function resetOverlayState() {
  sel.value = null;
  draggingSel.value = false;
  tool.value = "select";
  ops.value = [];
  activeOp.value = null;
  pickedHex.value = "";
  ocrText.value = "";
  ocrBusy.value = false;
  textDraft.value = null;
  bgImage.value = null;
  const canvas = canvasRef.value;
  if (canvas) {
    // Shrink backing GPU texture to 1x1 when hidden to release memory
    canvas.width = 1;
    canvas.height = 1;
  }
}

function loadSessionPayload(payload: CaptureSessionPayload) {
  resetOverlayState();
  session.value = payload;
  activeSessionId.value = payload.sessionId;
  toolbarWidth.value = payload.mode === "region" ? 280 : 760;
  renderCanvas();

  const img = new Image();
  img.crossOrigin = "anonymous";
  img.onload = () => {
    // Ignore stale image load if session already changed
    if (activeSessionId.value !== payload.sessionId) return;
    bgImage.value = img;
    renderCanvas();
  };
  img.onerror = () => {
    renderCanvas();
  };
  img.src = toMediaUrl(payload.tempRelPath);
}

onMounted(async () => {
  window.addEventListener("keydown", onKeyDown);
  window.addEventListener("resize", renderCanvas);

  unlistenStart = await safeListen<CaptureSessionPayload>(
    "capture-session-start",
    (payload) => {
      loadSessionPayload(payload);
    }
  );
  unlistenReset = await safeListen("capture-session-reset", () => {
    resetOverlayState();
  });

  if (props.sessionId) {
    renderCanvas();
    try {
      const payload = await api.getCaptureSession(props.sessionId);
      loadSessionPayload(payload);
    } catch {
      renderCanvas();
    }
  } else {
    // Fallback pull in case `capture-session-start` fired before Vue finished mounting on cold start
    try {
      const active = await api.getActiveCaptureSession();
      if (active) {
        loadSessionPayload(active);
      }
    } catch {
      // idle pre-warmed state
    }
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown);
  window.removeEventListener("resize", renderCanvas);
  unlistenStart?.();
  unlistenReset?.();
});
</script>

<template>
  <div
    class="fixed inset-0 overflow-hidden cursor-crosshair select-none bg-black/35"
    @contextmenu.prevent="cancelCapture"
  >
    <canvas
      ref="canvasRef"
      class="w-full h-full block"
      @pointerdown="onPointerDown"
      @pointermove="onPointerMove"
      @pointerup="onPointerUp"
      @dblclick="isRegionMode && sel && sel.w > 16 ? confirmRegionSelection() : undefined"
    />

    <!-- Top-center subtle guidance pill + guaranteed clickable escape button -->
    <div
      v-if="!sel || sel.w <= 4"
      class="fixed top-5 left-1/2 -translate-x-1/2 flex items-center gap-2 px-3.5 py-1.5 rounded-full bg-black/75 border border-white/15 text-white/90 text-xs shadow-lg"
      @pointerdown.stop
    >
      <span class="pointer-events-none">
        {{
          isRegionMode
            ? t("capture.guideRegion")
            : t("capture.guideShot")
        }}
      </span>
      <button
        type="button"
        class="px-2 py-0.5 rounded-full bg-white/15 hover:bg-red-500/80 text-white text-[11px] cursor-pointer transition-colors"
        @click="cancelCapture"
      >
        {{ t("capture.exit") }}
      </button>
    </div>

    <!-- Native size badge -->
    <div
      v-if="sel && sel.w > 2 && sel.h > 2"
      class="fixed px-2 py-0.5 rounded bg-black/80 text-white text-[11px] font-mono pointer-events-none"
      :style="{ left: `${sel.x}px`, top: `${Math.max(8, sel.y - 24)}px` }"
    >
      {{ nativeCropSize.w }} × {{ nativeCropSize.h }} px
      <span v-if="pickedHex" class="ml-2 text-amber-300">{{ pickedHex }} {{ t("capture.colorCopied") }}</span>
    </div>

    <!-- Inline text annotation box (WYSIWYG fontSize & strokeColor) -->
    <input
      v-if="textDraft"
      ref="textInputRef"
      v-model="textDraft.value"
      type="text"
      :placeholder="t('capture.textPlaceholder')"
      class="fixed z-40 px-2 py-0.5 rounded bg-black/70 font-semibold border border-[var(--accent)] outline-none min-w-[140px]"
      :style="{
        left: `${textDraft.x}px`,
        top: `${textDraft.y - Math.round(fontSize * 0.95)}px`,
        fontSize: `${fontSize}px`,
        color: strokeColor,
        lineHeight: 1.25,
      }"
      @pointerdown.stop
      @mousedown.stop
      @keydown.enter.stop.prevent="onTextInputEnter"
      @keydown.esc.stop.prevent="cancelTextDraft"
      @blur="onTextInputBlur"
    />

    <!-- Floating capture toolbar (compact confirm bar in region mode; full annotation bar in screenshot mode) -->
    <div
      v-if="sel && !draggingSel && sel.w > 12 && sel.h > 12"
      ref="toolbarRef"
      class="fixed z-30 flex flex-col items-start gap-1.5 text-white whitespace-nowrap"
      :style="toolbarPos"
      @pointerdown.stop
    >
      <div
        v-if="isRegionMode"
        class="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl bg-[#14161b]/95 border border-white/15 shadow-2xl whitespace-nowrap"
      >
        <span class="text-[11px] font-mono text-white/80 mr-1">
          {{ nativeCropSize.w }} × {{ nativeCropSize.h }}
        </span>
        <AppButton size="xs" variant="primary" @click="confirmRegionSelection">
          <AppIcon name="check" :size="13" /> {{ t("capture.confirmRegion") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" @click="resetRegionSelection">
          {{ t("capture.reselect") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" @click="cancelCapture">
          <AppIcon name="close" :size="13" />
        </AppButton>
      </div>

      <div
        v-else
        class="flex items-center gap-1 px-2 py-1.5 rounded-xl bg-[#14161b]/95 border border-white/15 shadow-2xl whitespace-nowrap"
      >
        <AppButton size="xs" variant="ghost" :active="tool === 'rect'" @click="tool = 'rect'">
          {{ t("capture.toolRect") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'arrow'" @click="tool = 'arrow'">
          {{ t("capture.toolArrow") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'pen'" @click="tool = 'pen'">
          {{ t("capture.toolPen") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'mosaic'" @click="tool = 'mosaic'">
          {{ t("capture.toolMosaic") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'text'" @click="tool = 'text'">
          {{ t("capture.toolText") }}
        </AppButton>
        <AppButton
          size="xs"
          variant="ghost"
          :active="tool === 'eyedropper'"
          @click="tool = 'eyedropper'"
        >
          {{ t("capture.toolEyedropper") }}
        </AppButton>
        <AppButton
          size="xs"
          variant="ghost"
          :disabled="ops.length === 0"
          @click="
            ops.pop();
            renderCanvas();
          "
        >
          <AppIcon name="undo" :size="13" />
        </AppButton>

        <div class="w-px h-4 bg-white/15 mx-0.5" />

        <div class="flex items-center gap-1 mr-1">
          <button
            v-for="c in COLORS"
            :key="c"
            type="button"
            class="w-3.5 h-3.5 rounded-full border cursor-pointer transition-transform"
            :class="strokeColor === c ? 'border-white ring-2 ring-white/50 scale-115' : 'border-white/30'"
            :style="{ backgroundColor: c }"
            :title="c"
            @click="strokeColor = c"
          />
          <!-- Dynamic swatch for custom color picked by eyedropper -->
          <button
            v-if="isCustomPickedColor"
            type="button"
            class="w-3.5 h-3.5 rounded-full border cursor-pointer transition-transform"
            :class="
              strokeColor === pickedHex
                ? 'border-white ring-2 ring-amber-400 scale-115'
                : 'border-white/40'
            "
            :style="{ backgroundColor: pickedHex }"
            :title="t('capture.pickedColorTitle', { hex: pickedHex })"
            @click="strokeColor = pickedHex"
          />
        </div>

        <div class="w-px h-4 bg-white/15 mx-0.5" />

        <AppButton size="xs" @click="runOcr" :disabled="ocrBusy">
          <AppIcon name="ocr" :size="13" /> {{ ocrBusy ? t("capture.ocrBusy") : "OCR" }}
        </AppButton>
        <AppButton size="xs" @click="finishAction('pin')">
          <AppIcon name="pin" :size="13" /> {{ t("capture.pin") }}
        </AppButton>
        <AppButton size="xs" @click="finishAction('note')">
          <AppIcon name="note" :size="13" /> {{ t("capture.note") }}
        </AppButton>
        <AppButton size="xs" :title="t('capture.saveTitle')" @click="finishAction('save')">
          <AppIcon name="download" :size="13" /> {{ t("capture.save") }}
        </AppButton>
        <AppButton size="xs" variant="primary" :title="t('capture.copyTitle')" @click="finishAction('copy')">
          <AppIcon name="check" :size="13" /> {{ t("capture.copy") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" @click="cancelCapture">
          <AppIcon name="close" :size="13" />
        </AppButton>
      </div>

      <!-- Secondary compact property bar (brush thickness / font size / picked color) -->
      <div
        v-if="showSubBar"
        class="flex items-center gap-2 px-2.5 py-1 rounded-lg bg-[#14161b]/92 border border-white/15 shadow-xl text-[11px]"
      >
        <template v-if="tool === 'text'">
          <span class="text-white/65">{{ t("capture.fontSize") }}</span>
          <button
            v-for="sz in FONT_PRESETS"
            :key="sz"
            type="button"
            class="px-1.5 py-0.5 rounded cursor-pointer transition-colors"
            :class="
              fontSize === sz
                ? 'bg-[var(--accent)] text-white'
                : 'bg-white/10 text-white/75 hover:bg-white/20'
            "
            @click="fontSize = sz"
          >
            {{ sz }}
          </button>
          <input
            v-model.number="fontSize"
            type="range"
            min="12"
            max="64"
            class="w-24 accent-[var(--accent)]"
          />
          <span class="font-mono text-white/80 w-9">{{ fontSize }}px</span>
        </template>

        <template v-else-if="tool === 'eyedropper'">
          <span
            class="w-3.5 h-3.5 rounded-sm border border-white/40 inline-block"
            :style="{ backgroundColor: strokeColor }"
          />
          <span class="font-mono text-amber-300">{{ strokeColor }}</span>
          <span class="text-white/65">{{ t("capture.eyedropperHint") }}</span>
        </template>

        <template v-else>
          <span class="text-white/65">
            {{ tool === "mosaic" ? t("capture.mosaicStrength") : t("capture.strokeWidth") }}
          </span>
          <button
            v-for="bw in BRUSH_PRESETS"
            :key="bw"
            type="button"
            class="w-6 h-6 rounded flex items-center justify-center cursor-pointer transition-colors"
            :class="
              brushSize === bw
                ? 'bg-[var(--accent)]'
                : 'bg-white/10 hover:bg-white/20'
            "
            :title="`${bw}px`"
            @click="brushSize = bw"
          >
            <span
              class="rounded-full bg-white block"
              :style="{
                width: `${Math.min(14, Math.max(3, bw))}px`,
                height: `${Math.min(14, Math.max(3, bw))}px`,
              }"
            />
          </button>
          <input
            v-model.number="brushSize"
            type="range"
            min="1"
            max="24"
            class="w-24 accent-[var(--accent)]"
          />
          <span class="font-mono text-white/80 w-8">{{ brushSize }}px</span>
        </template>
      </div>
    </div>

    <!-- Inline OCR extraction box -->
    <div
      v-if="ocrText"
      class="fixed bottom-6 left-1/2 -translate-x-1/2 z-40 w-[520px] max-w-[90vw] panel-card p-3 space-y-2 shadow-2xl"
      @pointerdown.stop
    >
      <div class="flex items-center justify-between text-xs font-medium">
        <span>{{ t("capture.ocrHeader") }}</span>
        <div class="flex items-center gap-1.5">
          <AppButton size="xs" variant="primary" @click="copyOcrText">
            {{ ocrCopied ? t("common.copied") : t("common.copy") }}
          </AppButton>
          <button
            type="button"
            class="text-[var(--text-muted)] hover:text-white cursor-pointer"
            @click="ocrText = ''"
          >
            <AppIcon name="close" :size="14" />
          </button>
        </div>
      </div>
      <textarea
        v-model="ocrText"
        rows="5"
        class="w-full p-2 rounded bg-[var(--bg-elevated)] text-xs selectable outline-none"
      />
    </div>
  </div>
</template>
