<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { api, safeListen, toMediaUrl } from "@/api/tauri";
import { useI18n } from "@/i18n";
import {
  ANNOTATION_COLORS,
  BRUSH_PRESETS,
  FONT_PRESETS,
  getHandlePoints,
  useImageAnnotation,
  type ToolMode,
} from "@/composables/useImageAnnotation";
import type { CaptureSessionPayload } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";

const props = defineProps<{ sessionId: string }>();
const { t } = useI18n();

interface HoveredWindowBox {
  x: number;
  y: number;
  w: number;
  h: number;
  nativeW: number;
  nativeH: number;
  title: string;
}

const WINDOW_CLICK_DRAG_THRESHOLD = 4;

const session = ref<CaptureSessionPayload | null>(null);
const activeSessionId = ref(props.sessionId);
const bgImage = ref<HTMLImageElement | null>(null);
const canvasRef = ref<HTMLCanvasElement | null>(null);
const toolbarRef = ref<HTMLDivElement | null>(null);
const toolbarWidth = ref(860);
let unlistenStart: (() => void) | null = null;
let unlistenReset: (() => void) | null = null;

const hoveredWindow = ref<HoveredWindowBox | null>(null);
let pendingWindowClick: HoveredWindowBox | null = null;
let hasPointerMoved = false;
const ocrText = ref("");
const extractMode = ref<"ocr" | "qr">("ocr");
const extractUrl = ref<string | null>(null);
const ocrBusy = ref(false);
const qrBusy = ref(false);
const ocrCopied = ref(false);
const textInputRef = ref<HTMLInputElement | null>(null);

let cachedCanvasCssW = 0;
let cachedCanvasCssH = 0;
let cachedCanvasDpr = 0;
let rafId: number | null = null;

const COLORS = ANNOTATION_COLORS;
const isRegionMode = computed(() => session.value?.mode === "region");

const {
  sel,
  selInteract,
  selOrigin,
  hoverCursor,
  pointerPos,
  tool,
  strokeColor,
  brushSize,
  fontSize,
  ops,
  undoStack,
  redoStack,
  activeOp,
  hoveredRectIdx,
  rectInteract,
  pickedHex,
  textDraft,
  isCustomPickedColor,
  showSubBar,
  nextStepNumber,
  selectTool: baseSelectTool,
  clearOps,
  hitTestRectAnnotations,
  hitTestSelection,
  drawRectHoverHandles,
  drawOperation,
  drawMagnifier,
  pushOp,
  undoOp,
  redoOp,
  openTextDraft,
  shouldRefocusTextDraftOnBlur,
  commitTextAnnotation,
  cancelTextDraft,
  pickColorAt,
  beginRectInteract,
  beginSelectionInteract,
  beginNewSelection,
  beginDrawOp,
  updateRectDrag,
  updateSelectionDrag,
  finishRectInteract,
  finishActiveOp,
  nudgeSelection,
  exportSelectionNativePng,
  resetAnnotationState,
} = useImageAnnotation({
  getImage: () => bgImage.value,
  getImageRect: () => ({ x: 0, y: 0, w: window.innerWidth, h: window.innerHeight }),
  isSelectionOnly: () => isRegionMode.value,
  requestRender: scheduleRender,
  onToolChanged: measureToolbarWidth,
});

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

function selectTool(next: ToolMode) {
  baseSelectTool(next);
}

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
  let top: number;
  if (below + estHeight + margin <= window.innerHeight) {
    top = below;
  } else if (sel.value.y - estHeight - 6 >= margin) {
    top = sel.value.y - estHeight - 6;
  } else {
    top = Math.max(margin, window.innerHeight - estHeight - margin);
  }
  return { left: `${left}px`, top: `${top}px` };
});

function findWindowAt(cssX: number, cssY: number): HoveredWindowBox | null {
  const wins = session.value?.windows;
  if (!wins || wins.length === 0) return null;
  const cssW = window.innerWidth;
  const cssH = window.innerHeight;
  const natW = bgImage.value?.naturalWidth || session.value?.width || cssW;
  const natH = bgImage.value?.naturalHeight || session.value?.height || cssH;
  if (cssW <= 0 || cssH <= 0 || natW <= 0 || natH <= 0) return null;

  const scaleX = cssW / natW;
  const scaleY = cssH / natH;

  for (const w of wins) {
    const x = w.x * scaleX;
    const y = w.y * scaleY;
    const width = w.width * scaleX;
    const height = w.height * scaleY;
    if (cssX >= x && cssX <= x + width && cssY >= y && cssY <= y + height) {
      return {
        x,
        y,
        w: width,
        h: height,
        nativeW: w.width,
        nativeH: w.height,
        title: w.title || "",
      };
    }
  }
  return null;
}

function scheduleRender() {
  if (rafId !== null) return;
  rafId = window.requestAnimationFrame(() => {
    rafId = null;
    renderCanvas();
  });
}

function renderCanvas() {
  const canvas = canvasRef.value;
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  const dpr = window.devicePixelRatio || 1;
  const cssW = window.innerWidth;
  const cssH = window.innerHeight;
  // Only reallocate backing GPU texture when size/DPR changes
  if (
    cachedCanvasCssW !== cssW ||
    cachedCanvasCssH !== cssH ||
    cachedCanvasDpr !== dpr
  ) {
    canvas.width = Math.round(cssW * dpr);
    canvas.height = Math.round(cssH * dpr);
    cachedCanvasCssW = cssW;
    cachedCanvasCssH = cssH;
    cachedCanvasDpr = dpr;
  }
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
      drawOperation(ctx, op, cssW, cssH);
    }

    // Draw Snipaste-style hover / drag handles for hovered or actively dragged rectangle
    const focusRectIdx = rectInteract.value?.index ?? hoveredRectIdx.value;
    if (
      focusRectIdx !== null &&
      !isRegionMode.value &&
      !selInteract.value &&
      !activeOp.value &&
      (tool.value === "rect" || tool.value === "select")
    ) {
      const targetOp = ops.value[focusRectIdx];
      if (targetOp && targetOp.tool === "rect") {
        drawRectHoverHandles(ctx, targetOp);
      }
    }
    ctx.restore();

    // Crisp selection border + 8 resize handles (4 corners + 4 midpoints)
    ctx.strokeStyle = isRegionMode.value ? "#ef4444" : "#5e6ad2";
    ctx.lineWidth = isRegionMode.value ? 1.5 : 2;
    ctx.strokeRect(x, y, w, h);

    ctx.fillStyle = "#ffffff";
    ctx.lineWidth = 1.5;
    for (const handle of getHandlePoints(sel.value)) {
      const hs = handle.key.length === 2 ? 7 : 6;
      const half = hs / 2;
      ctx.fillRect(handle.x - half, handle.y - half, hs, hs);
      ctx.strokeRect(handle.x - half, handle.y - half, hs, hs);
    }
  } else if (hoveredWindow.value && hoveredWindow.value.w > 2 && hoveredWindow.value.h > 2) {
    // Snipaste-style window hover highlight: brighten hovered window and draw crisp accent frame
    const { x, y, w, h } = hoveredWindow.value;
    ctx.save();
    ctx.beginPath();
    ctx.rect(x, y, w, h);
    ctx.clip();
    if (img) {
      ctx.drawImage(img, 0, 0, cssW, cssH);
    } else {
      ctx.clearRect(x, y, w, h);
    }
    ctx.restore();

    const inset = 1.5;
    const bx = x + inset;
    const by = y + inset;
    const bw = Math.max(1, w - inset * 2);
    const bh = Math.max(1, h - inset * 2);

    ctx.save();
    ctx.strokeStyle = isRegionMode.value ? "#ef4444" : "#5e6ad2";
    ctx.lineWidth = 3;
    ctx.strokeRect(bx, by, bw, bh);

    ctx.strokeStyle = "rgba(255, 255, 255, 0.55)";
    ctx.lineWidth = 1;
    ctx.strokeRect(bx + 1.5, by + 1.5, Math.max(1, bw - 3), Math.max(1, bh - 3));
    ctx.restore();
  }

  const shouldShowMag =
    tool.value === "eyedropper" ||
    !sel.value ||
    sel.value.w <= 4 ||
    selInteract.value !== null;
  drawMagnifier(ctx, cssW, cssH, { x: 0, y: 0, w: cssW, h: cssH }, shouldShowMag);
}

function onPointerDown(e: PointerEvent) {
  if (e.button !== 0) return;
  const x = e.clientX;
  const y = e.clientY;
  pointerPos.value = { x, y, inside: true };

  if (tool.value === "eyedropper") {
    pickColorAt(x, y);
    return;
  }

  // Snipaste-style: hovering a drawn rectangle's border or handles lets you move/resize it directly
  if (beginRectInteract(x, y)) {
    return;
  }

  // Always allow grabbing selection resize handles (or moving selection in select/region mode)
  if (beginSelectionInteract(x, y)) {
    return;
  }

  if (tool.value === "text" && sel.value) {
    e.preventDefault();
    openTextDraft(x, y);
    void nextTick(() => {
      window.requestAnimationFrame(() => {
        textInputRef.value?.focus();
      });
    });
    return;
  }

  if (tool.value === "step" && sel.value) {
    pushOp({
      tool: "step",
      color: strokeColor.value,
      lineWidth: brushSize.value,
      stepNumber: nextStepNumber(),
      points: [{ x, y }],
    });
    scheduleRender();
    return;
  }

  if (isRegionMode.value || tool.value === "select" || !sel.value) {
    const candidateWin = findWindowAt(x, y);
    pendingWindowClick = candidateWin;
    if (candidateWin) {
      hoveredWindow.value = candidateWin;
      beginNewSelection(x, y, true);
    } else {
      hoveredWindow.value = null;
      beginNewSelection(x, y, false);
    }
    clearOps();
    return;
  }

  beginDrawOp(x, y);
}

function onPointerMove(e: PointerEvent) {
  hasPointerMoved = true;
  const x = e.clientX;
  const y = e.clientY;
  pointerPos.value = { x, y, inside: true };

  if (updateRectDrag(x, y)) {
    return;
  }

  if (selInteract.value) {
    if (selInteract.value === "new" && pendingWindowClick) {
      const o = selOrigin.value;
      if (Math.hypot(x - o.pointerX, y - o.pointerY) < WINDOW_CLICK_DRAG_THRESHOLD) {
        scheduleRender();
        return;
      }
      pendingWindowClick = null;
      hoveredWindow.value = null;
    }
    updateSelectionDrag(x, y);
    return;
  }

  if (activeOp.value) {
    activeOp.value.points.push({ x, y });
    scheduleRender();
    return;
  }

  // Update dynamic cursor, rectangle hover highlight, window hover & live magnifier
  const prevHoverIdx = hoveredRectIdx.value;
  if (tool.value === "eyedropper") {
    hoveredRectIdx.value = null;
    hoveredWindow.value = null;
    hoverCursor.value = "crosshair";
  } else if (!sel.value || sel.value.w <= 4) {
    hoveredRectIdx.value = null;
    hoveredWindow.value = findWindowAt(x, y);
    hoverCursor.value = "crosshair";
  } else {
    hoveredWindow.value = null;
    const rectHit = hitTestRectAnnotations(x, y);
    if (rectHit) {
      hoveredRectIdx.value = rectHit.index;
      hoverCursor.value = rectHit.cursor;
    } else {
      hoveredRectIdx.value = null;
      const hit = hitTestSelection(x, y);
      hoverCursor.value = hit ? hit.cursor : "crosshair";
    }
  }
  if (
    prevHoverIdx !== hoveredRectIdx.value ||
    !sel.value ||
    sel.value.w <= 4 ||
    tool.value === "eyedropper"
  ) {
    scheduleRender();
  }
}

function onPointerUp() {
  if (finishRectInteract()) {
    return;
  }

  if (selInteract.value) {
    if (selInteract.value === "new" && pendingWindowClick) {
      const pw = pendingWindowClick;
      pendingWindowClick = null;
      hoveredWindow.value = null;
      sel.value = { x: pw.x, y: pw.y, w: pw.w, h: pw.h };
    }
    selInteract.value = null;
    if (sel.value && (sel.value.w <= 4 || sel.value.h <= 4)) {
      sel.value = null;
    }
    scheduleRender();
    measureToolbarWidth();
  } else if (activeOp.value) {
    finishActiveOp();
  }
}

function onPointerLeave() {
  pointerPos.value.inside = false;
  if (!rectInteract.value) {
    hoveredRectIdx.value = null;
  }
  if (!selInteract.value) {
    hoveredWindow.value = null;
  }
  scheduleRender();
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
  selInteract.value = null;
  pendingWindowClick = null;
  hoveredWindow.value = pointerPos.value.inside
    ? findWindowAt(pointerPos.value.x, pointerPos.value.y)
    : null;
  scheduleRender();
}

async function finishAction(action: "copy" | "save" | "pin" | "note") {
  if (textDraft.value) commitTextAnnotation();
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
      pinPhysicalX: (session.value?.displayX || 0) + crop.sx,
      pinPhysicalY: (session.value?.displayY || 0) + crop.sy,
    });
  } catch {
    await cancelCapture();
  }
}

async function runOcr() {
  if (textDraft.value) commitTextAnnotation();
  const crop = exportSelectionNativePng();
  if (!crop) return;
  extractMode.value = "ocr";
  extractUrl.value = null;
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

async function runQrScan() {
  if (textDraft.value) commitTextAnnotation();
  const crop = exportSelectionNativePng();
  if (!crop) return;
  extractMode.value = "qr";
  extractUrl.value = null;
  qrBusy.value = true;
  ocrCopied.value = false;
  try {
    const res = await api.decodeQrFromBase64(crop.pngBase64);
    extractUrl.value = res.url ?? null;
    ocrText.value = res.text || t("capture.qrEmpty");
  } catch (err) {
    ocrText.value = t("capture.qrFailed", { err: String(err) });
  } finally {
    qrBusy.value = false;
  }
}

async function openExtractedUrl() {
  if (!extractUrl.value) return;
  try {
    await api.openUrlInBrowser(extractUrl.value);
    await cancelCapture();
  } catch {
    // keep overlay open if browser launch fails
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
  if (shouldRefocusTextDraftOnBlur()) {
    textInputRef.value?.focus();
    return;
  }
  commitTextAnnotation();
}

function onTextInputEnter(e: KeyboardEvent) {
  if (e.isComposing) return;
  commitTextAnnotation();
}

function onKeyDown(e: KeyboardEvent) {
  if (e.isComposing) return;
  const targetTag = (e.target as HTMLElement | null)?.tagName;
  if (targetTag === "INPUT" || targetTag === "TEXTAREA") return;

  const isMod = (e.ctrlKey || e.metaKey) && !e.altKey;
  const keyLower = e.key.toLowerCase();

  // Undo / Redo
  if (isMod && !e.shiftKey && keyLower === "z") {
    e.preventDefault();
    undoOp();
    return;
  }
  if (isMod && (keyLower === "y" || (e.shiftKey && keyLower === "z"))) {
    e.preventDefault();
    redoOp();
    return;
  }

  // Copy HEX under cursor with plain 'C' key (Snipaste-style)
  if (!isMod && !e.altKey && !e.shiftKey && keyLower === "c" && pointerPos.value.inside) {
    e.preventDefault();
    pickColorAt(pointerPos.value.x, pointerPos.value.y);
    return;
  }

  if (isMod && !e.shiftKey && keyLower === "c") {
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

  // 1px (or 10px with Shift) selection nudge with arrow keys; Alt+Arrow resizes
  if (
    sel.value &&
    sel.value.w > 4 &&
    ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(e.key)
  ) {
    e.preventDefault();
    const step = e.shiftKey ? 10 : 1;
    const dx = e.key === "ArrowLeft" ? -step : e.key === "ArrowRight" ? step : 0;
    const dy = e.key === "ArrowUp" ? -step : e.key === "ArrowDown" ? step : 0;
    nudgeSelection(dx, dy, e.altKey);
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
  if (rafId !== null) {
    window.cancelAnimationFrame(rafId);
    rafId = null;
  }
  hoveredWindow.value = null;
  pendingWindowClick = null;
  hasPointerMoved = false;
  resetAnnotationState();
  ocrText.value = "";
  extractMode.value = "ocr";
  extractUrl.value = null;
  ocrBusy.value = false;
  qrBusy.value = false;
  bgImage.value = null;
  cachedCanvasCssW = 0;
  cachedCanvasCssH = 0;
  cachedCanvasDpr = 0;
  const canvas = canvasRef.value;
  if (canvas) {
    // Shrink backing GPU texture to 1x1 when hidden to release memory
    canvas.width = 1;
    canvas.height = 1;
  }
}

function syncInitialCursorHover() {
  const payload = session.value;
  if (!payload || sel.value || hasPointerMoved) return;
  if (
    payload.cursorX != null &&
    payload.cursorY != null &&
    payload.width > 0 &&
    payload.height > 0 &&
    window.innerWidth > 0 &&
    window.innerHeight > 0
  ) {
    const cx = (payload.cursorX * window.innerWidth) / payload.width;
    const cy = (payload.cursorY * window.innerHeight) / payload.height;
    pointerPos.value = { x: cx, y: cy, inside: true };
    hoveredWindow.value = findWindowAt(cx, cy);
  }
}

function onWindowResize() {
  syncInitialCursorHover();
  renderCanvas();
}

function loadSessionPayload(payload: CaptureSessionPayload) {
  resetOverlayState();
  session.value = payload;
  activeSessionId.value = payload.sessionId;
  toolbarWidth.value = payload.mode === "region" ? 280 : 880;
  syncInitialCursorHover();
  renderCanvas();

  const img = new Image();
  img.crossOrigin = "anonymous";
  img.onload = () => {
    if (activeSessionId.value !== payload.sessionId) return;
    bgImage.value = img;
    syncInitialCursorHover();
    renderCanvas();
  };
  img.onerror = () => {
    renderCanvas();
  };
  img.src = toMediaUrl(payload.tempRelPath);
}

onMounted(async () => {
  window.addEventListener("keydown", onKeyDown);
  window.addEventListener("resize", onWindowResize);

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
  if (rafId !== null) window.cancelAnimationFrame(rafId);
  window.removeEventListener("keydown", onKeyDown);
  window.removeEventListener("resize", onWindowResize);
  unlistenStart?.();
  unlistenReset?.();
});
</script>

<template>
  <div
    class="fixed inset-0 overflow-hidden select-none bg-black/35"
    :style="{ cursor: hoverCursor }"
    @contextmenu.prevent="cancelCapture"
  >
    <canvas
      ref="canvasRef"
      class="w-full h-full block"
      @pointerdown="onPointerDown"
      @pointermove="onPointerMove"
      @pointerup="onPointerUp"
      @pointerleave="onPointerLeave"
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
            : `${t("capture.guideShot")} · ${t("capture.magnifierCopyHint")}`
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

    <!-- Hovered window size & title badge (before selection) -->
    <div
      v-if="(!sel || sel.w <= 2) && hoveredWindow && hoveredWindow.w > 2 && hoveredWindow.h > 2"
      class="fixed px-2 py-0.5 rounded bg-black/80 text-white text-[11px] font-mono pointer-events-none max-w-[360px] truncate"
      :style="{
        left: `${Math.max(8, hoveredWindow.x)}px`,
        top: `${hoveredWindow.y >= 28 ? hoveredWindow.y - 24 : hoveredWindow.y + 8}px`,
      }"
    >
      {{ hoveredWindow.nativeW }} × {{ hoveredWindow.nativeH }} px
      <span v-if="hoveredWindow.title" class="ml-1.5 font-sans text-white/75">· {{ hoveredWindow.title }}</span>
    </div>

    <!-- Native size badge -->
    <div
      v-if="sel && sel.w > 2 && sel.h > 2"
      class="fixed px-2 py-0.5 rounded bg-black/80 text-white text-[11px] font-mono pointer-events-none"
      :style="{
        left: `${Math.max(8, sel.x)}px`,
        top: `${sel.y >= 28 ? sel.y - 24 : sel.y + 8}px`,
      }"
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

    <!-- Floating capture toolbar -->
    <div
      v-if="sel && !selInteract && sel.w > 12 && sel.h > 12"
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
        class="flex items-center gap-0.5 px-2 py-1.5 rounded-xl bg-[#14161b]/95 border border-white/15 shadow-2xl whitespace-nowrap"
      >
        <AppButton size="xs" variant="ghost" :active="tool === 'select'" @click="selectTool('select')">
          {{ t("capture.toolSelect") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'rect'" @click="selectTool('rect')">
          {{ t("capture.toolRect") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'arrow'" @click="selectTool('arrow')">
          {{ t("capture.toolArrow") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'pen'" @click="selectTool('pen')">
          {{ t("capture.toolPen") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'mosaic'" @click="selectTool('mosaic')">
          {{ t("capture.toolMosaic") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'blur'" @click="selectTool('blur')">
          {{ t("capture.toolBlur") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'step'" @click="selectTool('step')">
          {{ t("capture.toolStep") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" :active="tool === 'text'" @click="selectTool('text')">
          {{ t("capture.toolText") }}
        </AppButton>
        <AppButton
          size="xs"
          variant="ghost"
          :active="tool === 'eyedropper'"
          @click="selectTool('eyedropper')"
        >
          {{ t("capture.toolEyedropper") }}
        </AppButton>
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

        <AppButton size="xs" @click="runOcr" :disabled="ocrBusy || qrBusy">
          <AppIcon name="ocr" :size="13" /> {{ ocrBusy ? t("capture.ocrBusy") : "OCR" }}
        </AppButton>
        <AppButton size="xs" @click="runQrScan" :disabled="qrBusy || ocrBusy">
          <AppIcon name="qrcode" :size="13" /> {{ qrBusy ? t("capture.qrBusy") : t("capture.qr") }}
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

      <!-- Secondary compact property bar -->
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
            {{
              tool === "mosaic"
                ? t("capture.mosaicStrength")
                : tool === "blur"
                ? t("capture.blurStrength")
                : tool === "step"
                ? t("capture.stepSize")
                : t("capture.strokeWidth")
            }}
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

    <!-- Inline OCR / QR extraction box -->
    <div
      v-if="ocrText"
      class="fixed bottom-6 left-1/2 -translate-x-1/2 z-40 w-[520px] max-w-[90vw] panel-card p-3 space-y-2 shadow-2xl"
      @pointerdown.stop
    >
      <div class="flex items-center justify-between text-xs font-medium">
        <span>{{ extractMode === "qr" ? t("capture.qrHeader") : t("capture.ocrHeader") }}</span>
        <div class="flex items-center gap-1.5">
          <AppButton v-if="extractUrl" size="xs" @click="openExtractedUrl">
            <AppIcon name="external-link" :size="12" /> {{ t("main.openLink") }}
          </AppButton>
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
