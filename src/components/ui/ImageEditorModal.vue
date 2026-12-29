<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { save as saveFileDialog } from "@tauri-apps/plugin-dialog";
import { api, toMediaUrl } from "@/api/tauri";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import {
  ANNOTATION_COLORS,
  BRUSH_PRESETS,
  FONT_PRESETS,
  getHandlePoints,
  useImageAnnotation,
  type ImageRect,
} from "@/composables/useImageAnnotation";
import type { ImageEditRequest } from "@/types/models";
import AppButton from "./AppButton.vue";
import AppIcon from "./AppIcon.vue";

const props = defineProps<{
  request: ImageEditRequest | null;
  initialFitWidth?: boolean;
}>();

const emit = defineEmits<{
  close: [];
}>();

const { t } = useI18n();
const toast = useToastStore();
const stageRef = ref<HTMLDivElement | null>(null);
const canvasRef = ref<HTMLCanvasElement | null>(null);
const scrollRail = ref<HTMLDivElement | null>(null);
const textInputRef = ref<HTMLInputElement | null>(null);
const imgEl = ref<HTMLImageElement | null>(null);
const loadState = ref<"idle" | "loading" | "ready" | "error">("idle");
const busy = ref(false);
const ocrText = ref("");
const extractMode = ref<"ocr" | "qr">("ocr");
const extractUrl = ref<string | null>(null);
const ocrBusy = ref(false);
const qrBusy = ref(false);
const ocrCopied = ref(false);

const stageW = ref(0);
const stageH = ref(0);
const imgRect = ref<ImageRect>({ x: 0, y: 0, w: 0, h: 0 });
let cachedCanvasW = 0;
let cachedCanvasH = 0;
let cachedCanvasDpr = 0;
let checkerboardPattern: CanvasPattern | null = null;
let checkerboardCtx: CanvasRenderingContext2D | null = null;
let rafId: number | null = null;
let resizeObserver: ResizeObserver | null = null;
let loadToken = 0;
let draggingGlobal = false;

const PAD_X = 28;
const PAD_Y = 14;
const canOverwrite = computed(() => Boolean(props.request?.source));
const isFromMediaLibrary = computed(() => props.request?.source?.kind === "media");
const lastSavedLibrarySnapshot = ref<string | null>(null);
const draftTitle = ref("");
const editingTitle = ref(false);
const editingTitleInput = ref("");
const titleInputRef = ref<HTMLInputElement | null>(null);

const initialTitle = computed(() => (props.request?.title || "").trim());
const isTitleChanged = computed(
  () => Boolean(props.request) && draftTitle.value.trim() !== initialTitle.value
);

function startEditTitle() {
  if (!props.request) return;
  editingTitle.value = true;
  editingTitleInput.value = draftTitle.value || props.request.title || t("imageEditor.title");
  void nextTick(() => {
    titleInputRef.value?.focus();
    titleInputRef.value?.select();
  });
}

function cancelEditTitle() {
  editingTitle.value = false;
  editingTitleInput.value = "";
}

function commitEditTitle() {
  if (!editingTitle.value) return;
  const next = editingTitleInput.value.trim();
  editingTitle.value = false;
  editingTitleInput.value = "";
  if (next) {
    draftTitle.value = next;
  }
}

function normalizeByScale(val: number, scale: number): number {
  return scale > 0 ? Math.round((val / scale) * 1000) / 1000 : 0;
}

const currentEditSnapshot = computed(() => {
  const rw = imgRect.value.w;
  const rh = imgRect.value.h;
  const sr = rw > 0 && rh > 0 ? Math.sqrt(rw * rh) : 0;
  const s = sel.value;
  const normSel =
    s && rw > 0 && rh > 0
      ? {
          x: normalizeByScale(s.x, rw),
          y: normalizeByScale(s.y, rh),
          w: normalizeByScale(s.w, rw),
          h: normalizeByScale(s.h, rh),
        }
      : null;
  const normOps = ops.value.map((op) => ({
    tool: op.tool,
    color: op.color,
    lineWidth: normalizeByScale(op.lineWidth, sr),
    fontSize: op.fontSize !== undefined ? normalizeByScale(op.fontSize, sr) : undefined,
    stepNumber: op.stepNumber,
    text: op.text,
    points: op.points.map((p) => ({
      x: normalizeByScale(p.x, rw),
      y: normalizeByScale(p.y, rh),
    })),
  }));
  return JSON.stringify({ sel: normSel, ops: normOps, title: draftTitle.value.trim() });
});

const hasPixelChanges = computed(() => isCropped.value || ops.value.length > 0);
const hasImageChanges = computed(() => hasPixelChanges.value || isTitleChanged.value);

const saveToLibraryDisabledReason = computed<string | null>(() => {
  if (loadState.value !== "ready" || busy.value) return null;
  if (isFromMediaLibrary.value && !hasImageChanges.value) {
    return t("imageEditor.noChangesHint");
  }
  if (
    lastSavedLibrarySnapshot.value !== null &&
    lastSavedLibrarySnapshot.value === currentEditSnapshot.value
  ) {
    return t("imageEditor.alreadySavedHint");
  }
  return null;
});

const saveOverwriteDisabledReason = computed<string | null>(() => {
  if (loadState.value !== "ready" || busy.value || !canOverwrite.value) return null;
  const canRenameOnly = props.request?.source?.kind === "media" && isTitleChanged.value;
  if (!hasPixelChanges.value && !canRenameOnly) {
    return t("imageEditor.noChangesHint");
  }
  return null;
});

function scheduleRender() {
  if (rafId !== null) return;
  rafId = window.requestAnimationFrame(() => {
    rafId = null;
    renderCanvas();
  });
}

const annotation = useImageAnnotation({
  getImage: () => imgEl.value,
  getImageRect: () => imgRect.value,
  getZoom: () => zoom.value,
  preserveOpsOnNewSelection: true,
  cropDragInsideFullSelection: true,
  trackSelectionHistory: true,
  requestRender: scheduleRender,
});
const {
  sel,
  selInteract,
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
  isCropped,
  nextStepNumber,
  selectTool,
  selectFullImage,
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
  finishSelectionInteract,
  beginDrawOp,
  updateRectDrag,
  updateSelectionDrag,
  finishRectInteract,
  finishActiveOp,
  nudgeSelection,
  exportSelectionNativePng,
  resetAnnotationState,
} = annotation;

const fullSelection = computed(() => {
  const s = sel.value;
  return s && s.x === 0 && s.y === 0 && s.w === imgRect.value.w && s.h === imgRect.value.h;
});

const nativeCropSize = computed(() => {
  const img = imgEl.value;
  const rect = imgRect.value;
  if (!img || !sel.value || rect.w <= 0 || rect.h <= 0) {
    return { w: img?.naturalWidth || 0, h: img?.naturalHeight || 0 };
  }
  const scaleX = img.naturalWidth / rect.w;
  const scaleY = img.naturalHeight / rect.h;
  return {
    w: Math.max(1, Math.min(img.naturalWidth, Math.round(sel.value.w * scaleX))),
    h: Math.max(1, Math.min(img.naturalHeight, Math.round(sel.value.h * scaleY))),
  };
});

// Keep annotation coordinates fixed while the viewport moves or zooms.
const zoom = ref(1);
const scale = computed(() => imgRect.value.w * zoom.value / (imgEl.value?.naturalWidth || 1));
const scrollHeight = computed(() => Math.round(imgRect.value.h * zoom.value + PAD_Y * 2));
const spaceHeld = ref(false);
const dragOffsetY = ref<number | null>(null);
let fitMode: "width" | "image" | null = null;
let lastRailTop = 0;

function positionImage(y: number) {
  const r = imgRect.value;
  r.x = (stageW.value - r.w * zoom.value) / 2;
  const space = stageH.value - r.h * zoom.value;
  r.y = space >= 2 * PAD_Y ? space / 2 : Math.max(space - PAD_Y, Math.min(PAD_Y, y));
  hoveredRectIdx.value = null;
  pointerPos.value.inside = false;
  scheduleRender();
}

function fitImage(widthOnly = props.initialFitWidth, centerRow?: number) {
  const r = imgRect.value;
  if (!r.w || !r.h || !imgEl.value) return;
  const width = Math.max(1, stageW.value - 2 * PAD_X);
  const height = Math.max(1, stageH.value - 2 * PAD_Y);
  zoom.value = Math.min(width / r.w, widthOnly ? Infinity : height / r.h,
    imgEl.value.naturalWidth / r.w * (widthOnly ? 8 : 1.5));
  fitMode = widthOnly ? "width" : "image";
  positionImage(centerRow === undefined ? PAD_Y : stageH.value / 2 - centerRow * zoom.value);
}

function zoomCentered(target: number) {
  const r = imgRect.value;
  if (!r.w || !r.h || !imgEl.value) return;
  const min = Math.min(.05, Math.max(1, stageW.value - 2 * PAD_X) / imgEl.value.naturalWidth,
    Math.max(1, stageH.value - 2 * PAD_Y) / imgEl.value.naturalHeight);
  const factor = Math.max(min, Math.min(8, target)) / scale.value;
  fitMode = null;
  zoom.value *= factor;
  const center = stageH.value / 2;
  positionImage(center - (center - r.y) * factor);
}

function scrollImage() {
  // A queued scroll event from our previous paint must not undo a newer pan.
  if (!scrollRail.value || scrollRail.value.scrollTop === lastRailTop) return;
  lastRailTop = scrollRail.value.scrollTop;
  const y = PAD_Y - lastRailTop;
  if (Math.abs(imgRect.value.y - y) > 1) {
    positionImage(y);
  }
}

function onStageWheel(e: WheelEvent) {
  if (ocrText.value || !stageRef.value || !imgEl.value) return;
  e.preventDefault();
  if (draggingGlobal) return;
  const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? stageH.value : 1;
  const dy = e.deltaY * unit;
  if (e.ctrlKey || e.metaKey) {
    const factor = Math.exp(-Math.max(-240, Math.min(240, dy)) * .002);
    zoomCentered(scale.value * factor);
  } else if (dy && scrollHeight.value > stageH.value) {
    positionImage(imgRect.value.y - dy);
  }
  const { lx, ly, inside } = getLocalPoint(e);
  pointerPos.value = { x: lx, y: ly, inside };
}

function updateStageLayout(reset = false) {
  const stage = stageRef.value;
  if (!stage || !stage.clientWidth || !stage.clientHeight) return;
  const dy = (stage.clientHeight - stageH.value) / 2;
  const centerRow = imgRect.value.y < PAD_Y
    ? (stageH.value / 2 - imgRect.value.y) / zoom.value
    : undefined;
  stageW.value = stage.clientWidth;
  stageH.value = stage.clientHeight;
  const img = imgEl.value;
  if (!img) return;
  if (reset || !imgRect.value.w) {
    const base = Math.min(1, Math.max(.25, (stageW.value - PAD_X * 2) / img.naturalWidth),
      props.initialFitWidth ? 1 : Math.max(.25, (stageH.value - PAD_Y * 2) / img.naturalHeight));
    imgRect.value = { x: 0, y: 0, w: img.naturalWidth * base, h: img.naturalHeight * base };
    selectFullImage();
    fitImage();
  } else if (fitMode) {
    fitImage(fitMode === "width", centerRow);
  } else {
    positionImage(imgRect.value.y + dy);
  }
}

function drawCheckerboard(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number
) {
  if (!checkerboardPattern || checkerboardCtx !== ctx) {
    const cell = 10;
    const tile = document.createElement("canvas");
    tile.width = cell * 2;
    tile.height = cell * 2;
    const tctx = tile.getContext("2d");
    if (!tctx) return;
    tctx.fillStyle = "#262932";
    tctx.fillRect(0, 0, cell * 2, cell * 2);
    tctx.fillStyle = "#323642";
    tctx.fillRect(0, 0, cell, cell);
    tctx.fillRect(cell, cell, cell, cell);
    checkerboardPattern = ctx.createPattern(tile, "repeat");
    checkerboardCtx = ctx;
  }
  if (!checkerboardPattern) return;
  ctx.save();
  ctx.fillStyle = checkerboardPattern;
  ctx.fillRect(x, y, w, h);
  ctx.restore();
}

function renderCanvas() {
  const canvas = canvasRef.value;
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  const dpr = window.devicePixelRatio || 1;
  const cssW = stageW.value;
  const cssH = stageH.value;
  if (cssW <= 0 || cssH <= 0) return;

  if (
    cachedCanvasW !== cssW ||
    cachedCanvasH !== cssH ||
    cachedCanvasDpr !== dpr
  ) {
    canvas.width = Math.round(cssW * dpr);
    canvas.height = Math.round(cssH * dpr);
    cachedCanvasW = cssW;
    cachedCanvasH = cssH;
    cachedCanvasDpr = dpr;
  }

  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, cssW, cssH);

  const img = imgEl.value;
  const rect = imgRect.value;
  if (!img || rect.w <= 0 || rect.h <= 0) return;

  if (scrollRail.value) {
    scrollRail.value.scrollTop = PAD_Y - rect.y;
    lastRailTop = scrollRail.value.scrollTop;
  }
  const z = zoom.value;
  ctx.save();
  ctx.translate(rect.x, rect.y);
  ctx.scale(z, z);

  // Checkerboard backdrop for transparent PNGs
  if (!fullSelection.value) {
    drawCheckerboard(ctx, 0, 0, rect.w, rect.h);
    ctx.drawImage(img, 0, 0, rect.w, rect.h);
    ctx.fillStyle = "rgba(0, 0, 0, 0.48)";
    ctx.fillRect(0, 0, rect.w, rect.h);
  }

  if (sel.value && sel.value.w > 2 && sel.value.h > 2) {
    const s = sel.value;

    // Clip to crop region and draw crisp image + annotations
    ctx.save();
    ctx.beginPath();
    ctx.rect(s.x, s.y, s.w, s.h);
    ctx.clip();
    ctx.clearRect(s.x, s.y, s.w, s.h);
    drawCheckerboard(ctx, s.x, s.y, s.w, s.h);
    ctx.drawImage(img, 0, 0, rect.w, rect.h);

    const allOps = activeOp.value ? [...ops.value, activeOp.value] : ops.value;
    for (const op of allOps) {
      drawOperation(ctx, op, rect.w, rect.h);
    }

    const focusRectIdx = rectInteract.value?.index ?? hoveredRectIdx.value;
    if (
      focusRectIdx !== null &&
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

    // Crop border + 8 resize handles
    const emphasizeHandles = tool.value === "select" || isCropped.value || selInteract.value !== null;
    ctx.strokeStyle = emphasizeHandles ? "#5e6ad2" : "rgba(255, 255, 255, 0.35)";
    ctx.lineWidth = (emphasizeHandles ? 2 : 1) / z;
    ctx.strokeRect(s.x, s.y, s.w, s.h);

    if (emphasizeHandles) {
      ctx.fillStyle = "#ffffff";
      ctx.lineWidth = 1.5 / z;
      ctx.strokeStyle = "#5e6ad2";
      for (const handle of getHandlePoints(s)) {
        const hs = (handle.key.length === 2 ? 8 : 7) / z;
        const half = hs / 2;
        ctx.fillRect(handle.x - half, handle.y - half, hs, hs);
        ctx.strokeRect(handle.x - half, handle.y - half, hs, hs);
      }
    }
  }
  ctx.restore();

  drawMagnifier(
    ctx,
    cssW,
    cssH,
    rect,
    tool.value === "eyedropper" || selInteract.value !== null
  );
}

function getLocalPoint(e: MouseEvent): { lx: number; ly: number; inside: boolean } {
  const canvas = canvasRef.value;
  if (!canvas) return { lx: 0, ly: 0, inside: false };
  const cRect = canvas.getBoundingClientRect();
  const rect = imgRect.value;
  const lx = (e.clientX - cRect.left - rect.x) / zoom.value;
  const ly = (e.clientY - cRect.top - rect.y) / zoom.value;
  const inside = lx >= 0 && ly >= 0 && lx <= rect.w && ly <= rect.h;
  return { lx, ly, inside };
}

function attachGlobalDragListeners() {
  if (draggingGlobal) return;
  draggingGlobal = true;
  window.addEventListener("pointermove", onWindowPointerMove);
  window.addEventListener("pointerup", onWindowPointerUp);
  window.addEventListener("pointercancel", onWindowPointerUp);
}

function detachGlobalDragListeners() {
  if (!draggingGlobal) return;
  draggingGlobal = false;
  window.removeEventListener("pointermove", onWindowPointerMove);
  window.removeEventListener("pointerup", onWindowPointerUp);
  window.removeEventListener("pointercancel", onWindowPointerUp);
}

function onPointerDown(e: PointerEvent) {
  if (loadState.value !== "ready" || draggingGlobal) return;
  if (e.button === 1 || (e.button === 0 && spaceHeld.value)) {
    e.preventDefault();
    dragOffsetY.value = e.clientY - imgRect.value.y;
    attachGlobalDragListeners();
    return;
  }
  if (e.button !== 0) return;
  const rect = imgRect.value;
  const { lx, ly, inside } = getLocalPoint(e);
  pointerPos.value = { x: lx, y: ly, inside };

  if (tool.value === "eyedropper") {
    if (inside) pickColorAt(lx, ly);
    return;
  }

  if (inside && beginRectInteract(lx, ly)) {
    attachGlobalDragListeners();
    return;
  }

  // Allow grabbing selection handles even slightly outside the image border
  if (beginSelectionInteract(lx, ly)) {
    attachGlobalDragListeners();
    return;
  }

  if (!inside) return;

  if (tool.value === "text" && sel.value) {
    e.preventDefault();
    openTextDraft(lx, ly);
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
      points: [{ x: lx, y: ly }],
    });
    scheduleRender();
    return;
  }

  if (tool.value === "select" || !sel.value) {
    beginNewSelection(lx, ly, false);
    attachGlobalDragListeners();
    return;
  }

  const cx = Math.max(0, Math.min(rect.w, lx));
  const cy = Math.max(0, Math.min(rect.h, ly));
  beginDrawOp(cx, cy);
  attachGlobalDragListeners();
}

function onWindowPointerMove(e: PointerEvent) {
  if (dragOffsetY.value !== null) {
    positionImage(e.clientY - dragOffsetY.value);
    return;
  }
  const rect = imgRect.value;
  const { lx, ly, inside } = getLocalPoint(e);
  pointerPos.value = { x: lx, y: ly, inside };

  if (updateRectDrag(lx, ly)) {
    return;
  }
  if (selInteract.value) {
    updateSelectionDrag(lx, ly);
    return;
  }
  if (activeOp.value) {
    const cx = Math.max(0, Math.min(rect.w, lx));
    const cy = Math.max(0, Math.min(rect.h, ly));
    activeOp.value.points.push({ x: cx, y: cy });
    scheduleRender();
  }
}

function onWindowPointerUp() {
  detachGlobalDragListeners();
  if (dragOffsetY.value !== null) {
    dragOffsetY.value = null;
    return;
  }
  if (finishRectInteract()) return;
  if (selInteract.value) {
    if (!sel.value || sel.value.w <= 4 || sel.value.h <= 4) {
      const rect = imgRect.value;
      if (rect.w > 0 && rect.h > 0) {
        sel.value = { x: 0, y: 0, w: rect.w, h: rect.h };
      }
    }
    finishSelectionInteract();
  } else if (activeOp.value) {
    finishActiveOp();
  }
}

function onCanvasHoverMove(e: PointerEvent) {
  if (draggingGlobal || loadState.value !== "ready") return;
  const { lx, ly, inside } = getLocalPoint(e);
  pointerPos.value = { x: lx, y: ly, inside };

  const prevHoverIdx = hoveredRectIdx.value;
  if (tool.value === "eyedropper") {
    hoveredRectIdx.value = null;
    hoverCursor.value = inside ? "crosshair" : "default";
    scheduleRender();
    return;
  }

  const rectHit = inside ? hitTestRectAnnotations(lx, ly) : null;
  if (rectHit) {
    hoveredRectIdx.value = rectHit.index;
    hoverCursor.value = rectHit.cursor;
  } else {
    hoveredRectIdx.value = null;
    const selHit = hitTestSelection(lx, ly);
    if (selHit) {
      hoverCursor.value = selHit.cursor;
    } else {
      hoverCursor.value = inside ? "crosshair" : "default";
    }
  }

  if (prevHoverIdx !== hoveredRectIdx.value) {
    scheduleRender();
  }
}

function onPointerLeave() {
  if (draggingGlobal) return;
  pointerPos.value.inside = false;
  hoveredRectIdx.value = null;
  scheduleRender();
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

async function getExportResult() {
  if (textDraft.value) commitTextAnnotation();
  // Unedited scrolling captures already have a native-resolution PNG. Avoid a second full-size canvas.
  const png = props.request?.originalPng;
  const img = imgEl.value;
  if (png && img && fullSelection.value && ops.value.length === 0) {
    const pngBase64 = await new Promise<string>((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve((reader.result as string).split(",", 2)[1]);
      reader.onerror = () => reject(reader.error);
      reader.readAsDataURL(png);
    });
    return { pngBase64, width: img.naturalWidth, height: img.naturalHeight };
  }
  const result = exportSelectionNativePng();
  if (!result) toast.error(t("imageEditor.exportTooLarge"));
  return result;
}

async function copyImage() {
  if (busy.value) return;
  busy.value = true;
  try {
    const exported = await getExportResult();
    if (!exported) return;
    await api.copyImageBase64ToClipboard(exported.pngBase64);
    toast.success(t("pin.copiedToast"));
  } catch (err) {
    toast.error(t("imageEditor.saveFailed", { err: String(err) }));
  } finally {
    busy.value = false;
  }
}

async function saveImageAs() {
  if (busy.value) return;
  busy.value = true;
  try {
    const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
    const dest = await saveFileDialog({
      defaultPath: `mortisbox-edited-${stamp}.png`,
      filters: [
        { name: "PNG Image", extensions: ["png"] },
        { name: "JPEG Image", extensions: ["jpg", "jpeg"] },
        { name: "WebP Image", extensions: ["webp"] },
      ],
    });
    if (!dest) return;
    const exported = await getExportResult();
    if (!exported) return;
    await api.saveImageBase64ToPath(exported.pngBase64, dest);
    toast.success(t("pin.savedToast"));
  } catch (err) {
    toast.error(t("imageEditor.saveFailed", { err: String(err) }));
  } finally {
    busy.value = false;
  }
}

async function saveToLibrary() {
  if (busy.value || saveToLibraryDisabledReason.value) return;
  const snapshot = currentEditSnapshot.value;
  busy.value = true;
  try {
    const exported = await getExportResult();
    if (!exported) return;
    const customTitle = isTitleChanged.value ? draftTitle.value.trim() || null : null;
    await api.saveImageToLibrary(
      exported.pngBase64,
      exported.width,
      exported.height,
      false,
      null,
      null,
      customTitle
    );
    lastSavedLibrarySnapshot.value = snapshot;
    toast.success(t("imageEditor.savedToLibraryToast"));
  } catch (err) {
    toast.error(t("imageEditor.saveFailed", { err: String(err) }));
  } finally {
    busy.value = false;
  }
}

async function saveOverwrite() {
  if (busy.value || !props.request?.source || saveOverwriteDisabledReason.value) return;
  const source = props.request.source;
  const trimmedTitle = draftTitle.value.trim();

  // Rename-only fast path for Media Library items: avoid lossy/wasteful PNG re-encoding.
  if (!hasPixelChanges.value && source.kind === "media" && isTitleChanged.value && trimmedTitle) {
    busy.value = true;
    try {
      await api.renameMediaRecord(source.id, trimmedTitle);
      toast.success(t("imageEditor.savedOverwriteToast"));
      handleClose();
    } catch (err) {
      toast.error(t("imageEditor.saveFailed", { err: String(err) }));
    } finally {
      busy.value = false;
    }
    return;
  }

  busy.value = true;
  try {
    const exported = await getExportResult();
    if (!exported) return;
    await api.overwriteImageRecord({
      sourceKind: source.kind,
      sourceId: source.id,
      pngBase64: exported.pngBase64,
      width: exported.width,
      height: exported.height,
    });
    if (source.kind === "media" && isTitleChanged.value && trimmedTitle) {
      await api.renameMediaRecord(source.id, trimmedTitle);
    }
    toast.success(t("imageEditor.savedOverwriteToast"));
    handleClose();
  } catch (err) {
    toast.error(t("imageEditor.saveFailed", { err: String(err) }));
  } finally {
    busy.value = false;
  }
}

async function pinEditedImage() {
  if (busy.value) return;
  busy.value = true;
  try {
    const exported = await getExportResult();
    if (!exported) return;
    await api.openPinFromBase64(exported.pngBase64, exported.width, exported.height);
    toast.success(t("clipboard.pinnedToScreen"));
  } catch (err) {
    toast.error(t("main.pinFailed", { err: String(err) }));
  } finally {
    busy.value = false;
  }
}

async function runOcr() {
  extractMode.value = "ocr";
  extractUrl.value = null;
  ocrBusy.value = true;
  ocrCopied.value = false;
  try {
    const exported = await getExportResult();
    if (!exported) return;
    const res = await api.runNativeOcrOnBase64(exported.pngBase64);
    ocrText.value = res.text || t("capture.ocrEmpty");
  } catch (err) {
    ocrText.value = t("capture.ocrFailed", { err: String(err) });
  } finally {
    ocrBusy.value = false;
  }
}

async function runQrScan() {
  extractMode.value = "qr";
  extractUrl.value = null;
  qrBusy.value = true;
  ocrCopied.value = false;
  try {
    const exported = await getExportResult();
    if (!exported) return;
    const res = await api.decodeQrFromBase64(exported.pngBase64);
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
  } catch (err) {
    toast.error(t("clipboard.openUrlFailed", { err: String(err) }));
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

function resetEditorState() {
  zoom.value = 1;
  spaceHeld.value = false;
  dragOffsetY.value = null;
  detachGlobalDragListeners();
  if (rafId !== null) {
    window.cancelAnimationFrame(rafId);
    rafId = null;
  }
  resetAnnotationState();
  imgEl.value = null;
  imgRect.value = { x: 0, y: 0, w: 0, h: 0 };
  ocrText.value = "";
  extractMode.value = "ocr";
  extractUrl.value = null;
  ocrBusy.value = false;
  qrBusy.value = false;
  busy.value = false;
  lastSavedLibrarySnapshot.value = null;
  draftTitle.value = "";
  editingTitle.value = false;
  editingTitleInput.value = "";
  cachedCanvasW = 0;
  cachedCanvasH = 0;
  cachedCanvasDpr = 0;
  checkerboardPattern = null;
  checkerboardCtx = null;
}

function loadRequestImage(req: ImageEditRequest | null) {
  loadToken++;
  const currentToken = loadToken;
  resetEditorState();

  if (!req) {
    loadState.value = "idle";
    return;
  }

  draftTitle.value = req.title || "";
  loadState.value = "loading";
  const img = new Image();
  if (!req.relPath.startsWith("data:")) {
    img.crossOrigin = "anonymous";
  }
  img.onload = () => {
    if (loadToken !== currentToken) return;
    imgEl.value = img;
    loadState.value = "ready";
    void nextTick(() => {
      updateStageLayout(true);
    });
  };
  img.onerror = () => {
    if (loadToken !== currentToken) return;
    loadState.value = "error";
    toast.error(t("imageEditor.loadFailed"));
  };
  img.src = toMediaUrl(req.relPath);
}

function handleClose() {
  resetEditorState();
  emit("close");
}

function releaseSpace(e: KeyboardEvent) {
  if (e.code === "Space") spaceHeld.value = false;
}

function onWindowBlur() {
  spaceHeld.value = false;
  if (draggingGlobal) onWindowPointerUp();
}

function onKeyDown(e: KeyboardEvent) {
  if (!props.request || e.isComposing) return;
  const targetTag = (e.target as HTMLElement | null)?.tagName;
  if (targetTag === "INPUT" || targetTag === "TEXTAREA") return;

  const isMod = (e.ctrlKey || e.metaKey) && !e.altKey;
  const keyLower = e.key.toLowerCase();

  if (e.code === "Space" && !isMod && !e.altKey) {
    e.preventDefault();
    spaceHeld.value = true;
    return;
  }
  if (isMod && ["0", "1", "=", "+", "-"].includes(e.key)) {
    e.preventDefault();
    if (draggingGlobal) return;
    if (e.key === "0") fitImage();
    else if (e.key === "1") zoomCentered(1);
    else zoomCentered(scale.value * (e.key === "-" ? 1 / 1.2 : 1.2));
    return;
  }
  if (e.key === "Escape") {
    e.preventDefault();
    e.stopPropagation();
    if (textDraft.value) {
      cancelTextDraft();
    } else if (ocrText.value) {
      ocrText.value = "";
    } else {
      handleClose();
    }
    return;
  }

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

  if (!isMod && !e.altKey && !e.shiftKey && keyLower === "c" && pointerPos.value.inside) {
    e.preventDefault();
    pickColorAt(pointerPos.value.x, pointerPos.value.y);
    return;
  }

  if (isMod && !e.shiftKey && keyLower === "c") {
    const selectedText = window.getSelection?.()?.toString();
    if (selectedText && selectedText.length > 0) return;
    e.preventDefault();
    void copyImage();
    return;
  }

  if (isMod && !e.shiftKey && keyLower === "s") {
    e.preventDefault();
    if (canOverwrite.value) {
      if (!saveOverwriteDisabledReason.value) void saveOverwrite();
    } else if (!saveToLibraryDisabledReason.value) {
      void saveToLibrary();
    }
    return;
  }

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
  }
}

watch(
  () => props.request,
  (req) => {
    loadRequestImage(req);
    void nextTick(() => {
      observeStage();
    });
  },
  { immediate: true }
);

function observeStage() {
  resizeObserver?.disconnect();
  resizeObserver = null;
  if (!stageRef.value || typeof ResizeObserver === "undefined") return;
  resizeObserver = new ResizeObserver(() => {
    updateStageLayout(false);
  });
  resizeObserver.observe(stageRef.value);
}

onMounted(() => {
  window.addEventListener("keydown", onKeyDown, true);
  window.addEventListener("keyup", releaseSpace, true);
  window.addEventListener("blur", onWindowBlur);
  observeStage();
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown, true);
  window.removeEventListener("keyup", releaseSpace, true);
  window.removeEventListener("blur", onWindowBlur);
  resizeObserver?.disconnect();
  resetEditorState();
});
</script>

<template>
  <Teleport to="body">
    <div
      v-if="request"
      class="fixed inset-0 z-[80] flex flex-col bg-[#0f1116]/95 backdrop-blur-sm text-white select-none"
    >
      <!-- Top Action Bar -->
      <div
        data-tauri-drag-region
        class="shrink-0 flex items-center justify-between gap-2 flex-nowrap px-4 py-2.5 border-b border-white/10 bg-[#14161b]/95"
      >
        <div data-tauri-drag-region class="flex-1 flex items-center gap-2 min-w-0 overflow-hidden">
          <template v-if="editingTitle">
            <AppIcon name="edit" :size="15" class="text-[var(--accent)] shrink-0" />
            <input
              ref="titleInputRef"
              v-model="editingTitleInput"
              type="text"
              class="flex-1 min-w-[72px] max-w-[220px] h-6 px-2 rounded bg-white/12 border border-[var(--accent)] outline-none text-[13px] font-semibold text-white"
              @keydown.enter.stop.prevent="commitEditTitle"
              @keydown.esc.stop.prevent="cancelEditTitle"
              @blur="commitEditTitle"
            />
          </template>
          <button
            v-else
            type="button"
            class="flex items-center gap-2 h-6 min-w-0 text-left hover:text-white/85 cursor-pointer transition-colors"
            :title="t('media.clickRename')"
            @click.stop="startEditTitle"
          >
            <AppIcon name="edit" :size="15" class="text-[var(--accent)] shrink-0" />
            <span class="text-[13px] font-semibold truncate max-w-[220px]">
              {{ draftTitle || request.title || t("imageEditor.title") }}
            </span>
          </button>
          <span
            v-if="loadState === 'ready'"
            class="px-2 py-0.5 rounded bg-white/10 text-[11px] font-mono text-white/80 shrink-0"
          >
            {{ nativeCropSize.w }} × {{ nativeCropSize.h }} px
          </span>
          <span
            v-if="pickedHex"
            class="text-[11px] font-mono text-amber-300 shrink-0"
          >
            {{ pickedHex }} {{ t("capture.colorCopied") }}
          </span>
        </div>

        <div class="flex flex-wrap items-center gap-1.5 shrink-0">
          <AppButton
            size="xs"
            variant="ghost"
            :disabled="loadState !== 'ready' || ocrBusy || qrBusy"
            @click="runOcr"
          >
            <AppIcon name="ocr" :size="13" /> {{ ocrBusy ? t("capture.ocrBusy") : "OCR" }}
          </AppButton>
          <AppButton
            size="xs"
            variant="ghost"
            :disabled="loadState !== 'ready' || qrBusy || ocrBusy"
            @click="runQrScan"
          >
            <AppIcon name="qrcode" :size="13" /> {{ qrBusy ? t("capture.qrBusy") : t("capture.qr") }}
          </AppButton>
          <AppButton
            size="xs"
            variant="ghost"
            :disabled="loadState !== 'ready' || busy"
            @click="pinEditedImage"
          >
            <AppIcon name="pin" :size="13" /> {{ t("capture.pin") }}
          </AppButton>

          <div class="w-px h-4 bg-white/15 mx-0.5" />

          <AppButton
            size="xs"
            :disabled="loadState !== 'ready' || busy"
            :title="t('imageEditor.saveAsTitle')"
            @click="saveImageAs"
          >
            <AppIcon name="download" :size="13" /> {{ t("imageEditor.saveAs") }}
          </AppButton>
          <AppButton
            size="xs"
            :disabled="loadState !== 'ready' || busy || Boolean(saveToLibraryDisabledReason)"
            :title="saveToLibraryDisabledReason ?? t('imageEditor.saveToLibraryTitle')"
            @click="saveToLibrary"
          >
            <AppIcon name="media" :size="13" /> {{ t("imageEditor.saveToLibrary") }}
          </AppButton>
          <AppButton
            v-if="canOverwrite"
            size="xs"
            class="!border-[var(--accent)]/60 !bg-[var(--accent-soft)] !text-white hover:!bg-[var(--accent)]"
            :disabled="loadState !== 'ready' || busy || Boolean(saveOverwriteDisabledReason)"
            :title="saveOverwriteDisabledReason ?? t('imageEditor.saveOverwriteTitle')"
            @click="saveOverwrite"
          >
            <AppIcon name="check" :size="13" /> {{ t("imageEditor.saveOverwrite") }}
          </AppButton>
          <AppButton
            size="xs"
            variant="primary"
            :disabled="loadState !== 'ready' || busy"
            :title="t('imageEditor.copyTitle')"
            @click="copyImage"
          >
            <AppIcon name="copy" :size="13" /> {{ t("imageEditor.copy") }}
          </AppButton>
          <button
            type="button"
            class="p-1.5 rounded-lg hover:bg-white/15 text-white cursor-pointer"
            :title="t('common.close')"
            @click="handleClose"
          >
            <AppIcon name="close" :size="16" />
          </button>
        </div>
      </div>

      <div class="flex items-center justify-between shrink-0 px-4 pt-1.5 gap-3 text-xs text-white/60">
        <div class="flex items-center gap-4 overflow-hidden whitespace-nowrap">
          <span class="hidden sm:inline">{{ t("imageEditor.zoomHint") }}</span>
        </div>
        <div v-if="loadState === 'ready'" class="zoom-tools" :title="t('imageEditor.zoomHint')"
          @pointerdown.stop @mousedown.prevent>
          <button type="button" :title="t('imageEditor.zoomOut')" :aria-label="t('imageEditor.zoomOut')" @click="zoomCentered(scale / 1.2)"><AppIcon name="minus" :size="13" /></button>
          <button type="button" class="tabular-nums min-w-12" :title="t('imageEditor.actualSize') + ' (Ctrl + 1)'"
            @click="zoomCentered(1)">{{ Math.round(scale * 100) }}%</button>
          <button type="button" :title="t('imageEditor.zoomIn')" :aria-label="t('imageEditor.zoomIn')" @click="zoomCentered(scale * 1.2)"><AppIcon name="plus" :size="13" /></button>
          <button type="button" @click="fitImage(false)">{{ t('imageEditor.fit') }}</button>
          <button type="button" @click="fitImage(true)">{{ t('imageEditor.fitWidth') }}</button>
        </div>
      </div>

      <!-- Canvas Stage -->
      <div ref="stageRef" class="flex-1 relative min-h-0 overflow-hidden" @wheel="onStageWheel">
        <canvas
          ref="canvasRef"
          class="w-full h-full block"
          :style="{ cursor: dragOffsetY !== null ? 'grabbing' : spaceHeld ? 'grab' : hoverCursor }"
          @pointerdown="onPointerDown"
          @pointermove="onCanvasHoverMove"
          @pointerleave="onPointerLeave"
        />

        <div v-if="scrollHeight > stageH" ref="scrollRail"
          class="absolute inset-y-0 right-0 w-4 overflow-y-auto" @scroll="scrollImage">
          <div :style="{ height: scrollHeight + 'px' }" />
        </div>
        <div
          v-if="loadState === 'error'"
          class="absolute inset-0 flex items-center justify-center text-sm text-white/70"
        >
          {{ t("imageEditor.loadFailed") }}
        </div>

        <!-- Inline WYSIWYG text annotation box -->
        <input
          v-if="textDraft"
          ref="textInputRef"
          v-model="textDraft.value"
          type="text"
          :placeholder="t('capture.textPlaceholder')"
          class="absolute z-40 px-2 py-0.5 rounded bg-black/75 font-semibold border border-[var(--accent)] outline-none min-w-[140px]"
          :style="{
            left: `${imgRect.x + textDraft.x * zoom}px`,
            top: `${imgRect.y + (textDraft.y - Math.round(fontSize * 0.95)) * zoom}px`,
            transformOrigin: 'top left',
            transform: `scale(${zoom})`,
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

        <!-- Inline OCR / QR extraction box -->
        <div
          v-if="ocrText"
          class="absolute bottom-4 left-1/2 -translate-x-1/2 z-40 w-[520px] max-w-[90vw] panel-card p-3 space-y-2 shadow-2xl"
          @pointerdown.stop
        >
          <div class="flex items-center justify-between text-xs font-medium text-[var(--text-primary)]">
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
            rows="4"
            class="w-full p-2 rounded bg-[var(--bg-elevated)] text-xs text-[var(--text-primary)] selectable outline-none"
          />
        </div>
      </div>

      <!-- Bottom Annotation Toolbar -->
      <div
        class="shrink-0 border-t border-white/10 bg-[#14161b]/95 px-4 py-2 flex flex-col items-center gap-1.5"
      >
        <!-- Secondary property bar / compact hint -->
        <div
          v-if="showSubBar"
          class="flex items-center gap-2 px-2.5 py-1 rounded-lg bg-white/5 border border-white/10 text-[11px]"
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

        <div v-else class="text-[11px] text-white/50">
          {{ t("imageEditor.cropHint") }} · {{ t("capture.magnifierCopyHint") }}
        </div>

        <!-- Primary tools + Undo/Redo + Colors -->
        <div class="flex flex-wrap items-center justify-center gap-0.5 whitespace-nowrap">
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

          <div class="w-px h-4 bg-white/15 mx-1" />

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

          <div class="w-px h-4 bg-white/15 mx-1" />

          <div class="flex items-center gap-1.5 px-1">
            <button
              v-for="c in ANNOTATION_COLORS"
              :key="c"
              type="button"
              class="w-4 h-4 rounded-full border cursor-pointer transition-transform"
              :class="
                strokeColor === c
                  ? 'border-white ring-2 ring-white/50 scale-110'
                  : 'border-white/30'
              "
              :style="{ backgroundColor: c }"
              :title="c"
              @click="strokeColor = c"
            />
            <button
              v-if="isCustomPickedColor"
              type="button"
              class="w-4 h-4 rounded-full border cursor-pointer transition-transform"
              :class="
                strokeColor === pickedHex
                  ? 'border-white ring-2 ring-amber-400 scale-110'
                  : 'border-white/40'
              "
              :style="{ backgroundColor: pickedHex }"
              :title="t('capture.pickedColorTitle', { hex: pickedHex })"
              @click="strokeColor = pickedHex"
            />
          </div>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.zoom-tools {
  display: flex;
  align-items: center;
  flex-shrink: 0;
  padding: 3px;
  border-radius: 10px;
  border: 1px solid #ffffff26;
  background: #15181ded;
  color: white;
  font-size: 12px;
  box-shadow: 0 2px 10px #0002;
  opacity: .72;
  transition: opacity .12s;
}
.zoom-tools:hover, .zoom-tools:focus-within { opacity: 1; }
.zoom-tools button { padding: 0 7px; height: 26px; min-width: 26px; cursor: pointer; border-radius: 6px; }
.zoom-tools button:hover { background: #ffffff20; }
</style>
