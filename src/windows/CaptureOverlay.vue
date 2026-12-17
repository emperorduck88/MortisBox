<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { api, safeListen, toMediaUrl } from "@/api/tauri";
import { useI18n } from "@/i18n";
import type { CaptureSessionPayload } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";

const props = defineProps<{ sessionId: string }>();
const { t } = useI18n();

type ToolMode =
  | "select"
  | "rect"
  | "arrow"
  | "pen"
  | "mosaic"
  | "blur"
  | "step"
  | "text"
  | "eyedropper";

type SelHandle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";
type SelInteractKind = "new" | "move" | SelHandle;
type RectInteractKind = "move" | SelHandle;

interface DrawOp {
  tool: Exclude<ToolMode, "select" | "eyedropper">;
  color: string;
  lineWidth: number;
  fontSize?: number;
  stepNumber?: number;
  points: Array<{ x: number; y: number }>;
  text?: string;
}

type HistoryAction =
  | { type: "push"; op: DrawOp }
  | {
      type: "update";
      index: number;
      before: Array<{ x: number; y: number }>;
      after: Array<{ x: number; y: number }>;
    };

interface PixelSample {
  natX: number;
  natY: number;
  r: number;
  g: number;
  b: number;
  hex: string;
}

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

const sel = ref<{ x: number; y: number; w: number; h: number } | null>(null);
const hoveredWindow = ref<HoveredWindowBox | null>(null);
let pendingWindowClick: HoveredWindowBox | null = null;
let hasPointerMoved = false;
const selInteract = ref<SelInteractKind | null>(null);
const selOrigin = ref({
  pointerX: 0,
  pointerY: 0,
  x: 0,
  y: 0,
  w: 0,
  h: 0,
});
const hoverCursor = ref("crosshair");
const pointerPos = ref<{ x: number; y: number; inside: boolean }>({
  x: 0,
  y: 0,
  inside: false,
});

const tool = ref<ToolMode>("select");
const strokeColor = ref("#ef4444");
const brushSize = ref(3);
const fontSize = ref(18);
const ops = ref<DrawOp[]>([]);
const undoStack = ref<HistoryAction[]>([]);
const redoStack = ref<HistoryAction[]>([]);
const activeOp = ref<DrawOp | null>(null);
const hoveredRectIdx = ref<number | null>(null);
const rectInteract = ref<{
  index: number;
  kind: RectInteractKind;
  pointerX: number;
  pointerY: number;
  box: { x: number; y: number; w: number; h: number };
  beforePoints: Array<{ x: number; y: number }>;
} | null>(null);
const pickedHex = ref("");
const ocrText = ref("");
const extractMode = ref<"ocr" | "qr">("ocr");
const extractUrl = ref<string | null>(null);
const ocrBusy = ref(false);
const qrBusy = ref(false);
const ocrCopied = ref(false);
const textDraft = ref<{ x: number; y: number; value: string } | null>(null);
const textInputRef = ref<HTMLInputElement | null>(null);
let textDraftOpenedAt = 0;

// Performance caches: reused 1x1 probe, lazy mosaic/blur offscreen sources, rAF coalescing
let probeCanvas: HTMLCanvasElement | null = null;
let probeCtx: CanvasRenderingContext2D | null = null;
let cachedCanvasCssW = 0;
let cachedCanvasCssH = 0;
let cachedCanvasDpr = 0;
let rafId: number | null = null;

interface MosaicCacheEntry {
  blockSize: number;
  cols: number;
  rows: number;
  data: Uint8ClampedArray;
}
const mosaicCache = new Map<number, MosaicCacheEntry>();
let blurOffscreen: HTMLCanvasElement | null = null;

const COLORS = ["#ef4444", "#f59e0b", "#22c55e", "#3b82f6", "#ffffff", "#111827"];
const BRUSH_PRESETS = [2, 4, 8, 14];
const FONT_PRESETS = [14, 18, 24, 32];

const isRegionMode = computed(() => session.value?.mode === "region");

const showSubBar = computed(
  () =>
    !isRegionMode.value &&
    ["rect", "arrow", "pen", "mosaic", "blur", "step", "text", "eyedropper"].includes(
      tool.value
    )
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

function nextStepNumber(): number {
  let maxNum = 0;
  for (const op of ops.value) {
    if (op.tool === "step" && op.stepNumber && op.stepNumber > maxNum) {
      maxNum = op.stepNumber;
    }
  }
  return maxNum + 1;
}

function selectTool(next: ToolMode) {
  if (textDraft.value) {
    commitTextAnnotation();
  }
  // Clicking an active annotation tool toggles back to selection move/resize mode
  tool.value = tool.value === next && next !== "select" ? "select" : next;
  if (tool.value !== "rect" && tool.value !== "select") {
    hoveredRectIdx.value = null;
    rectInteract.value = null;
  }
  measureToolbarWidth();
  scheduleRender();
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

function ensureProbeCtx(): CanvasRenderingContext2D | null {
  if (!probeCanvas) {
    probeCanvas = document.createElement("canvas");
    probeCanvas.width = 1;
    probeCanvas.height = 1;
    probeCtx = probeCanvas.getContext("2d", { willReadFrequently: true });
  }
  return probeCtx;
}

function sampleNativePixel(cssX: number, cssY: number): PixelSample | null {
  const img = bgImage.value;
  if (!img || window.innerWidth <= 0 || window.innerHeight <= 0) return null;
  const natX = Math.min(
    img.naturalWidth - 1,
    Math.max(0, Math.round((cssX * img.naturalWidth) / window.innerWidth))
  );
  const natY = Math.min(
    img.naturalHeight - 1,
    Math.max(0, Math.round((cssY * img.naturalHeight) / window.innerHeight))
  );
  const pctx = ensureProbeCtx();
  if (!pctx) return null;
  pctx.drawImage(img, natX, natY, 1, 1, 0, 0, 1, 1);
  const px = pctx.getImageData(0, 0, 1, 1).data;
  const hex =
    "#" +
    [px[0], px[1], px[2]]
      .map((n) => n.toString(16).padStart(2, "0"))
      .join("")
      .toUpperCase();
  return { natX, natY, r: px[0], g: px[1], b: px[2], hex };
}

function ensureMosaicSource(blockSize: number): MosaicCacheEntry | null {
  const img = bgImage.value;
  if (!img || window.innerWidth <= 0 || window.innerHeight <= 0) return null;
  const key = Math.max(6, Math.round(blockSize));
  const cached = mosaicCache.get(key);
  if (cached) return cached;

  const cols = Math.max(1, Math.ceil(window.innerWidth / key));
  const rows = Math.max(1, Math.ceil(window.innerHeight / key));
  const tiny = document.createElement("canvas");
  tiny.width = cols;
  tiny.height = rows;
  const tctx = tiny.getContext("2d", { willReadFrequently: true });
  if (!tctx) return null;
  tctx.imageSmoothingEnabled = true;
  tctx.drawImage(img, 0, 0, cols, rows);
  const data = tctx.getImageData(0, 0, cols, rows).data;
  const entry: MosaicCacheEntry = { blockSize: key, cols, rows, data };
  mosaicCache.set(key, entry);
  return entry;
}

function ensureBlurCanvas(): HTMLCanvasElement | null {
  if (blurOffscreen) return blurOffscreen;
  const img = bgImage.value;
  if (!img) return null;
  const bw = Math.max(32, Math.round(img.naturalWidth * 0.25));
  const bh = Math.max(32, Math.round(img.naturalHeight * 0.25));
  const c = document.createElement("canvas");
  c.width = bw;
  c.height = bh;
  const bctx = c.getContext("2d");
  if (!bctx) return null;
  bctx.filter = "blur(4px)";
  // Draw slightly overscaled to eliminate dark edge bleed from Gaussian blur
  bctx.drawImage(img, -4, -4, bw + 8, bh + 8);
  bctx.filter = "none";
  blurOffscreen = c;
  return c;
}

function getHandlePoints(box: { x: number; y: number; w: number; h: number }) {
  const mx = box.x + box.w / 2;
  const my = box.y + box.h / 2;
  return [
    { key: "nw" as SelHandle, x: box.x, y: box.y, cursor: "nwse-resize" },
    { key: "n" as SelHandle, x: mx, y: box.y, cursor: "ns-resize" },
    { key: "ne" as SelHandle, x: box.x + box.w, y: box.y, cursor: "nesw-resize" },
    { key: "e" as SelHandle, x: box.x + box.w, y: my, cursor: "ew-resize" },
    { key: "se" as SelHandle, x: box.x + box.w, y: box.y + box.h, cursor: "nwse-resize" },
    { key: "s" as SelHandle, x: mx, y: box.y + box.h, cursor: "ns-resize" },
    { key: "sw" as SelHandle, x: box.x, y: box.y + box.h, cursor: "nesw-resize" },
    { key: "w" as SelHandle, x: box.x, y: my, cursor: "ew-resize" },
  ];
}

function getRectBounds(op: DrawOp): { x: number; y: number; w: number; h: number } | null {
  if (op.tool !== "rect" || op.points.length < 2) return null;
  const p0 = op.points[0];
  const pLast = op.points[op.points.length - 1];
  return {
    x: Math.min(p0.x, pLast.x),
    y: Math.min(p0.y, pLast.y),
    w: Math.abs(pLast.x - p0.x),
    h: Math.abs(pLast.y - p0.y),
  };
}

function getRectHandlePoints(box: { x: number; y: number; w: number; h: number }) {
  const handles = getHandlePoints(box);
  return handles.filter((h) => {
    if (h.key === "n" || h.key === "s") return box.w >= 24;
    if (h.key === "e" || h.key === "w") return box.h >= 24;
    return true;
  });
}

function hitTestSingleRect(
  op: DrawOp,
  x: number,
  y: number,
  includeHandles: boolean
): { kind: RectInteractKind; cursor: string } | null {
  const box = getRectBounds(op);
  if (!box) return null;

  if (includeHandles) {
    const handleRadius = 8;
    for (const h of getRectHandlePoints(box)) {
      if (Math.abs(x - h.x) <= handleRadius && Math.abs(y - h.y) <= handleRadius) {
        return { kind: h.key, cursor: h.cursor };
      }
    }
  }

  const band = Math.max(6, op.lineWidth / 2 + 4);
  const inOuterX = x >= box.x - band && x <= box.x + box.w + band;
  const inOuterY = y >= box.y - band && y <= box.y + box.h + band;
  if (!inOuterX || !inOuterY) return null;

  const nearTop = Math.abs(y - box.y) <= band;
  const nearBottom = Math.abs(y - (box.y + box.h)) <= band;
  const nearLeft = Math.abs(x - box.x) <= band;
  const nearRight = Math.abs(x - (box.x + box.w)) <= band;
  if (nearTop || nearBottom || nearLeft || nearRight) {
    return { kind: "move", cursor: "move" };
  }

  return null;
}

function hitTestRectAnnotations(
  x: number,
  y: number
): { index: number; kind: RectInteractKind; cursor: string } | null {
  if (isRegionMode.value || (tool.value !== "rect" && tool.value !== "select")) {
    return null;
  }

  // Prioritize the currently hovered rectangle's resize handles so dragging corners never flickers
  const curIdx = hoveredRectIdx.value;
  if (curIdx !== null && curIdx >= 0 && curIdx < ops.value.length) {
    const curOp = ops.value[curIdx];
    if (curOp.tool === "rect") {
      const box = getRectBounds(curOp);
      if (box) {
        for (const h of getRectHandlePoints(box)) {
          if (Math.abs(x - h.x) <= 8 && Math.abs(y - h.y) <= 8) {
            return { index: curIdx, kind: h.key, cursor: h.cursor };
          }
        }
      }
    }
  }

  // Topmost rectangle first: check border and handles
  for (let i = ops.value.length - 1; i >= 0; i--) {
    const op = ops.value[i];
    if (op.tool !== "rect") continue;
    const hit = hitTestSingleRect(op, x, y, true);
    if (hit) {
      return { index: i, ...hit };
    }
  }

  return null;
}

function drawRectHoverHandles(ctx: CanvasRenderingContext2D, op: DrawOp) {
  const box = getRectBounds(op);
  if (!box) return;
  ctx.save();
  // Subtle Snipaste-style dashed highlight & circular corner/midpoint control points
  ctx.strokeStyle = "rgba(255, 255, 255, 0.75)";
  ctx.lineWidth = 1;
  ctx.setLineDash([4, 3]);
  ctx.strokeRect(box.x, box.y, box.w, box.h);
  ctx.setLineDash([]);

  for (const h of getRectHandlePoints(box)) {
    ctx.beginPath();
    ctx.arc(h.x, h.y, 4.5, 0, Math.PI * 2);
    ctx.fillStyle = "#ffffff";
    ctx.fill();
    ctx.lineWidth = 1.5;
    ctx.strokeStyle = "#5e6ad2";
    ctx.stroke();
  }
  ctx.restore();
}

function hitTestSelection(
  x: number,
  y: number
): { kind: SelInteractKind; cursor: string } | null {
  const box = sel.value;
  if (!box || box.w < 6 || box.h < 6) return null;

  const hitRadius = 9;
  for (const h of getHandlePoints(box)) {
    if (Math.abs(x - h.x) <= hitRadius && Math.abs(y - h.y) <= hitRadius) {
      return { kind: h.key, cursor: h.cursor };
    }
  }

  // Also allow dragging near border edges directly
  const edgeBand = 5;
  const inX = x >= box.x - edgeBand && x <= box.x + box.w + edgeBand;
  const inY = y >= box.y - edgeBand && y <= box.y + box.h + edgeBand;
  if (inX && Math.abs(y - box.y) <= edgeBand) return { kind: "n", cursor: "ns-resize" };
  if (inX && Math.abs(y - (box.y + box.h)) <= edgeBand) return { kind: "s", cursor: "ns-resize" };
  if (inY && Math.abs(x - box.x) <= edgeBand) return { kind: "w", cursor: "ew-resize" };
  if (inY && Math.abs(x - (box.x + box.w)) <= edgeBand) return { kind: "e", cursor: "ew-resize" };

  // Inside selection: move box when in select or region mode
  if (
    (tool.value === "select" || isRegionMode.value) &&
    x >= box.x &&
    x <= box.x + box.w &&
    y >= box.y &&
    y <= box.y + box.h
  ) {
    return { kind: "move", cursor: "move" };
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

function drawMagnifier(ctx: CanvasRenderingContext2D, cssW: number, cssH: number) {
  const img = bgImage.value;
  if (!img || !pointerPos.value.inside) return;
  const shouldShow =
    tool.value === "eyedropper" ||
    !sel.value ||
    sel.value.w <= 4 ||
    selInteract.value !== null;
  if (!shouldShow) return;

  const { x, y } = pointerPos.value;
  const sample = sampleNativePixel(x, y);
  if (!sample) return;

  const gridCells = 15; // odd so center pixel is exact
  const half = Math.floor(gridCells / 2);
  const zoom = 8;
  const viewSize = gridCells * zoom; // 120px
  const pad = 6;
  const infoH = 44;
  const cardW = viewSize + pad * 2;
  const cardH = viewSize + pad * 2 + infoH;

  let cardX = x + 18;
  let cardY = y + 18;
  if (cardX + cardW + 8 > cssW) cardX = x - cardW - 18;
  if (cardY + cardH + 8 > cssH) cardY = y - cardH - 18;
  cardX = Math.max(8, Math.min(cssW - cardW - 8, cardX));
  cardY = Math.max(8, Math.min(cssH - cardH - 8, cardY));

  ctx.save();
  // Card backdrop
  ctx.fillStyle = "rgba(16, 18, 24, 0.94)";
  ctx.strokeStyle = "rgba(255, 255, 255, 0.2)";
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.roundRect(cardX, cardY, cardW, cardH, 10);
  ctx.fill();
  ctx.stroke();

  const vx = cardX + pad;
  const vy = cardY + pad;

  // Pixelated zoomed view
  ctx.save();
  ctx.beginPath();
  ctx.rect(vx, vy, viewSize, viewSize);
  ctx.clip();
  ctx.fillStyle = "#000000";
  ctx.fillRect(vx, vy, viewSize, viewSize);
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(
    img,
    sample.natX - half,
    sample.natY - half,
    gridCells,
    gridCells,
    vx,
    vy,
    viewSize,
    viewSize
  );

  // Subtle pixel grid
  ctx.strokeStyle = "rgba(255, 255, 255, 0.12)";
  ctx.lineWidth = 0.5;
  ctx.beginPath();
  for (let i = 1; i < gridCells; i++) {
    ctx.moveTo(vx + i * zoom, vy);
    ctx.lineTo(vx + i * zoom, vy + viewSize);
    ctx.moveTo(vx, vy + i * zoom);
    ctx.lineTo(vx + viewSize, vy + i * zoom);
  }
  ctx.stroke();

  // Crosshair & center pixel highlight
  const centerPxX = vx + half * zoom;
  const centerPxY = vy + half * zoom;
  ctx.strokeStyle = "rgba(94, 106, 210, 0.85)";
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(centerPxX + zoom / 2, vy);
  ctx.lineTo(centerPxX + zoom / 2, centerPxY);
  ctx.moveTo(centerPxX + zoom / 2, centerPxY + zoom);
  ctx.lineTo(centerPxX + zoom / 2, vy + viewSize);
  ctx.moveTo(vx, centerPxY + zoom / 2);
  ctx.lineTo(centerPxX, centerPxY + zoom / 2);
  ctx.moveTo(centerPxX + zoom, centerPxY + zoom / 2);
  ctx.lineTo(vx + viewSize, centerPxY + zoom / 2);
  ctx.stroke();

  ctx.strokeStyle = "#ffffff";
  ctx.lineWidth = 1.5;
  ctx.strokeRect(centerPxX + 0.5, centerPxY + 0.5, zoom - 1, zoom - 1);
  ctx.restore();

  // Info footer
  const infoY = vy + viewSize + 6;
  ctx.fillStyle = sample.hex;
  ctx.fillRect(vx, infoY + 2, 12, 12);
  ctx.strokeStyle = "rgba(255,255,255,0.45)";
  ctx.lineWidth = 1;
  ctx.strokeRect(vx, infoY + 2, 12, 12);

  ctx.font = '600 11px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace';
  ctx.fillStyle = "#f8fafc";
  ctx.fillText(sample.hex, vx + 17, infoY + 12);

  ctx.font = '10px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace';
  ctx.fillStyle = "rgba(226, 232, 240, 0.78)";
  ctx.fillText(`(${sample.r},${sample.g},${sample.b})`, vx, infoY + 27);
  ctx.fillStyle = "rgba(148, 163, 184, 0.85)";
  ctx.fillText(`X:${sample.natX} Y:${sample.natY}`, vx, infoY + 39);
  ctx.restore();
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

  drawMagnifier(ctx, cssW, cssH);
}

function interpolatePoints(
  points: Array<{ x: number; y: number }>,
  stepDist: number
): Array<{ x: number; y: number }> {
  if (points.length <= 1) return points;
  const out: Array<{ x: number; y: number }> = [points[0]];
  const step = Math.max(2, stepDist);
  for (let i = 1; i < points.length; i++) {
    const a = points[i - 1];
    const b = points[i];
    const dx = b.x - a.x;
    const dy = b.y - a.y;
    const dist = Math.hypot(dx, dy);
    if (dist <= step) {
      out.push(b);
    } else {
      const count = Math.ceil(dist / step);
      for (let k = 1; k <= count; k++) {
        const t = k / count;
        out.push({ x: a.x + dx * t, y: a.y + dy * t });
      }
    }
  }
  return out;
}

function drawOperation(
  ctx: CanvasRenderingContext2D,
  op: DrawOp,
  cssW: number,
  cssH: number
) {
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
    // True pixel mosaic sampled from downscaled original screenshot
    const blockSize = Math.max(8, Math.round(6 + op.lineWidth * 1.4));
    const source = ensureMosaicSource(blockSize);
    if (source) {
      const brushRadiusCells = Math.max(0, Math.round(op.lineWidth / 6));
      const pts = interpolatePoints(op.points, blockSize * 0.45);
      const visited = new Set<number>();
      for (const pt of pts) {
        const cx = Math.floor(pt.x / source.blockSize);
        const cy = Math.floor(pt.y / source.blockSize);
        for (let dy = -brushRadiusCells; dy <= brushRadiusCells; dy++) {
          for (let dx = -brushRadiusCells; dx <= brushRadiusCells; dx++) {
            const gx = cx + dx;
            const gy = cy + dy;
            if (gx < 0 || gy < 0 || gx >= source.cols || gy >= source.rows) continue;
            const cellIdx = gy * source.cols + gx;
            if (visited.has(cellIdx)) continue;
            visited.add(cellIdx);
            const off = cellIdx * 4;
            ctx.fillStyle = `rgb(${source.data[off]},${source.data[off + 1]},${source.data[off + 2]})`;
            ctx.fillRect(
              gx * source.blockSize,
              gy * source.blockSize,
              source.blockSize + 0.5,
              source.blockSize + 0.5
            );
          }
        }
      }
    }
  } else if (op.tool === "blur") {
    // True Gaussian blur using lazily cached 1/4-res blurred offscreen canvas
    const blurred = ensureBlurCanvas();
    if (blurred) {
      const radius = Math.max(10, op.lineWidth * 2.2);
      const pts = interpolatePoints(op.points, radius * 0.4);
      ctx.beginPath();
      for (const pt of pts) {
        ctx.moveTo(pt.x + radius, pt.y);
        ctx.arc(pt.x, pt.y, radius, 0, Math.PI * 2);
      }
      ctx.clip();
      ctx.imageSmoothingEnabled = true;
      ctx.drawImage(blurred, 0, 0, cssW, cssH);
    }
  } else if (op.tool === "step") {
    const num = op.stepNumber ?? 1;
    const radius = Math.max(12, Math.round(10 + op.lineWidth * 1.1));
    ctx.beginPath();
    ctx.arc(p0.x, p0.y, radius, 0, Math.PI * 2);
    ctx.fillStyle = op.color;
    ctx.fill();
    ctx.lineWidth = 2;
    ctx.strokeStyle = op.color.toLowerCase() === "#ffffff" ? "#111827" : "#ffffff";
    ctx.stroke();

    ctx.fillStyle = op.color.toLowerCase() === "#ffffff" ? "#111827" : "#ffffff";
    ctx.font = `700 ${Math.round(radius * 1.12)}px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(String(num), p0.x, p0.y + 0.5);
  } else if (op.tool === "text" && op.text) {
    const fz = op.fontSize || 18;
    ctx.font = `600 ${fz}px -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif`;
    ctx.fillText(op.text, p0.x, p0.y);
  }
  ctx.restore();
}

function pushOp(op: DrawOp) {
  ops.value.push(op);
  undoStack.value.push({ type: "push", op });
  redoStack.value = [];
}

function undoOp() {
  const action = undoStack.value.pop();
  if (!action) return;
  if (action.type === "push") {
    ops.value.pop();
  } else {
    const target = ops.value[action.index];
    if (target) {
      target.points = action.before.map((p) => ({ ...p }));
    }
  }
  redoStack.value.push(action);
  if (hoveredRectIdx.value !== null && hoveredRectIdx.value >= ops.value.length) {
    hoveredRectIdx.value = null;
  }
  rectInteract.value = null;
  scheduleRender();
}

function redoOp() {
  const action = redoStack.value.pop();
  if (!action) return;
  if (action.type === "push") {
    ops.value.push(action.op);
  } else {
    const target = ops.value[action.index];
    if (target) {
      target.points = action.after.map((p) => ({ ...p }));
    }
  }
  undoStack.value.push(action);
  scheduleRender();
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
  if (sel.value) {
    const rectHit = hitTestRectAnnotations(x, y);
    if (rectHit) {
      const targetOp = ops.value[rectHit.index];
      const box = targetOp ? getRectBounds(targetOp) : null;
      if (targetOp && box) {
        if (textDraft.value) commitTextAnnotation();
        hoveredRectIdx.value = rectHit.index;
        hoverCursor.value = rectHit.cursor;
        rectInteract.value = {
          index: rectHit.index,
          kind: rectHit.kind,
          pointerX: x,
          pointerY: y,
          box: { ...box },
          beforePoints: [
            { x: box.x, y: box.y },
            { x: box.x + box.w, y: box.y + box.h },
          ],
        };
        scheduleRender();
        return;
      }
    }
  }

  // Always allow grabbing selection resize handles (or moving selection in select/region mode)
  const hit = hitTestSelection(x, y);
  if (hit && sel.value) {
    if (textDraft.value) commitTextAnnotation();
    hoveredRectIdx.value = null;
    selInteract.value = hit.kind;
    selOrigin.value = {
      pointerX: x,
      pointerY: y,
      x: sel.value.x,
      y: sel.value.y,
      w: sel.value.w,
      h: sel.value.h,
    };
    scheduleRender();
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
    selInteract.value = "new";
    selOrigin.value = { pointerX: x, pointerY: y, x, y, w: 0, h: 0 };
    if (candidateWin) {
      hoveredWindow.value = candidateWin;
      sel.value = null;
    } else {
      hoveredWindow.value = null;
      sel.value = { x, y, w: 0, h: 0 };
    }
    ops.value = [];
    undoStack.value = [];
    redoStack.value = [];
    hoveredRectIdx.value = null;
    rectInteract.value = null;
    scheduleRender();
    return;
  }

  hoveredRectIdx.value = null;
  activeOp.value = {
    tool: tool.value,
    color: strokeColor.value,
    lineWidth: brushSize.value,
    points: [{ x, y }],
  };
  scheduleRender();
}

function onPointerMove(e: PointerEvent) {
  hasPointerMoved = true;
  const x = e.clientX;
  const y = e.clientY;
  const cssW = window.innerWidth;
  const cssH = window.innerHeight;
  pointerPos.value = { x, y, inside: true };

  if (rectInteract.value) {
    const ri = rectInteract.value;
    const targetOp = ops.value[ri.index];
    if (targetOp) {
      const dx = x - ri.pointerX;
      const dy = y - ri.pointerY;
      const b = ri.box;

      if (ri.kind === "move") {
        const nx = Math.max(0, Math.min(cssW - b.w, b.x + dx));
        const ny = Math.max(0, Math.min(cssH - b.h, b.y + dy));
        targetOp.points = [
          { x: nx, y: ny },
          { x: nx + b.w, y: ny + b.h },
        ];
      } else {
        let x1 = b.x;
        let y1 = b.y;
        let x2 = b.x + b.w;
        let y2 = b.y + b.h;
        if (ri.kind.includes("w")) x1 = Math.max(0, Math.min(cssW, b.x + dx));
        if (ri.kind.includes("e")) x2 = Math.max(0, Math.min(cssW, b.x + b.w + dx));
        if (ri.kind.includes("n")) y1 = Math.max(0, Math.min(cssH, b.y + dy));
        if (ri.kind.includes("s")) y2 = Math.max(0, Math.min(cssH, b.y + b.h + dy));
        const nx = Math.min(x1, x2);
        const ny = Math.min(y1, y2);
        const nw = Math.max(4, Math.abs(x2 - x1));
        const nh = Math.max(4, Math.abs(y2 - y1));
        targetOp.points = [
          { x: nx, y: ny },
          { x: nx + nw, y: ny + nh },
        ];
      }
      scheduleRender();
    }
    return;
  }

  if (selInteract.value) {
    const o = selOrigin.value;
    const dx = x - o.pointerX;
    const dy = y - o.pointerY;

    if (selInteract.value === "new") {
      if (pendingWindowClick) {
        if (Math.hypot(dx, dy) < WINDOW_CLICK_DRAG_THRESHOLD) {
          scheduleRender();
          return;
        }
        pendingWindowClick = null;
        hoveredWindow.value = null;
      }
      sel.value = {
        x: Math.min(o.pointerX, x),
        y: Math.min(o.pointerY, y),
        w: Math.abs(x - o.pointerX),
        h: Math.abs(y - o.pointerY),
      };
    } else if (selInteract.value === "move") {
      const nx = Math.max(0, Math.min(cssW - o.w, o.x + dx));
      const ny = Math.max(0, Math.min(cssH - o.h, o.y + dy));
      sel.value = { x: nx, y: ny, w: o.w, h: o.h };
    } else {
      let x1 = o.x;
      let y1 = o.y;
      let x2 = o.x + o.w;
      let y2 = o.y + o.h;
      const k = selInteract.value;
      if (k.includes("w")) x1 = Math.max(0, Math.min(cssW, o.x + dx));
      if (k.includes("e")) x2 = Math.max(0, Math.min(cssW, o.x + o.w + dx));
      if (k.includes("n")) y1 = Math.max(0, Math.min(cssH, o.y + dy));
      if (k.includes("s")) y2 = Math.max(0, Math.min(cssH, o.y + o.h + dy));
      sel.value = {
        x: Math.min(x1, x2),
        y: Math.min(y1, y2),
        w: Math.max(4, Math.abs(x2 - x1)),
        h: Math.max(4, Math.abs(y2 - y1)),
      };
    }
    scheduleRender();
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
  if (rectInteract.value) {
    const ri = rectInteract.value;
    const targetOp = ops.value[ri.index];
    if (targetOp) {
      const finalBox = getRectBounds(targetOp);
      if (finalBox) {
        const afterPoints = [
          { x: finalBox.x, y: finalBox.y },
          { x: finalBox.x + finalBox.w, y: finalBox.y + finalBox.h },
        ];
        targetOp.points = afterPoints;
        const changed =
          ri.beforePoints[0].x !== afterPoints[0].x ||
          ri.beforePoints[0].y !== afterPoints[0].y ||
          ri.beforePoints[1].x !== afterPoints[1].x ||
          ri.beforePoints[1].y !== afterPoints[1].y;
        if (changed) {
          undoStack.value.push({
            type: "update",
            index: ri.index,
            before: ri.beforePoints.map((p) => ({ ...p })),
            after: afterPoints.map((p) => ({ ...p })),
          });
          redoStack.value = [];
        }
      }
    }
    rectInteract.value = null;
    if (pointerPos.value.inside && sel.value) {
      const rectHit = hitTestRectAnnotations(pointerPos.value.x, pointerPos.value.y);
      hoveredRectIdx.value = rectHit ? rectHit.index : null;
      hoverCursor.value = rectHit
        ? rectHit.cursor
        : hitTestSelection(pointerPos.value.x, pointerPos.value.y)?.cursor || "crosshair";
    }
    scheduleRender();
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
    const op = activeOp.value;
    activeOp.value = null;
    if (op.tool === "rect") {
      const box = getRectBounds(op);
      if (box && (box.w >= 3 || box.h >= 3)) {
        op.points = [
          { x: box.x, y: box.y },
          { x: box.x + box.w, y: box.y + box.h },
        ];
        pushOp(op);
        if (pointerPos.value.inside) {
          const rectHit = hitTestRectAnnotations(pointerPos.value.x, pointerPos.value.y);
          hoveredRectIdx.value = rectHit ? rectHit.index : null;
          hoverCursor.value = rectHit ? rectHit.cursor : "crosshair";
        }
      }
    } else {
      pushOp(op);
    }
    scheduleRender();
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

function commitTextAnnotation() {
  if (textDraft.value && textDraft.value.value.trim()) {
    pushOp({
      tool: "text",
      color: strokeColor.value,
      lineWidth: 2,
      fontSize: fontSize.value,
      points: [{ x: textDraft.value.x, y: textDraft.value.y }],
      text: textDraft.value.value.trim(),
    });
  }
  textDraft.value = null;
  scheduleRender();
}

function pickColorAt(x: number, y: number) {
  const sample = sampleNativePixel(x, y);
  if (!sample) return;
  pickedHex.value = sample.hex;
  // Automatically apply picked color as the active color for pen/rect/arrow/text/step
  strokeColor.value = sample.hex;
  measureToolbarWidth();
  void navigator.clipboard?.writeText(sample.hex);
}

/**
 * Render cropped selection at native display resolution (with annotations scaled cleanly).
 */
function exportSelectionNativePng(): {
  pngBase64: string;
  width: number;
  height: number;
  sx: number;
  sy: number;
} | null {
  const img = bgImage.value;
  if (!img || !sel.value || sel.value.w < 4 || sel.value.h < 4) return null;
  const cssW = window.innerWidth;
  const cssH = window.innerHeight;
  const scaleX = img.naturalWidth / cssW;
  const scaleY = img.naturalHeight / cssH;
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
    drawOperation(ctx, op, cssW, cssH);
  }
  ctx.restore();

  const dataUrl = out.toDataURL("image/png");
  return {
    pngBase64: dataUrl.replace(/^data:image\/png;base64,/, ""),
    width: sw,
    height: sh,
    sx,
    sy,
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
  scheduleRender();
}

function nudgeSelection(dx: number, dy: number, resizeMode: boolean) {
  if (!sel.value || sel.value.w < 4 || sel.value.h < 4) return;
  const cssW = window.innerWidth;
  const cssH = window.innerHeight;
  const b = sel.value;
  if (resizeMode) {
    sel.value = {
      x: b.x,
      y: b.y,
      w: Math.max(4, Math.min(cssW - b.x, b.w + dx)),
      h: Math.max(4, Math.min(cssH - b.y, b.h + dy)),
    };
  } else {
    sel.value = {
      x: Math.max(0, Math.min(cssW - b.w, b.x + dx)),
      y: Math.max(0, Math.min(cssH - b.h, b.y + dy)),
      w: b.w,
      h: b.h,
    };
  }
  scheduleRender();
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
  sel.value = null;
  hoveredWindow.value = null;
  pendingWindowClick = null;
  hasPointerMoved = false;
  selInteract.value = null;
  hoverCursor.value = "crosshair";
  tool.value = "select";
  ops.value = [];
  undoStack.value = [];
  redoStack.value = [];
  activeOp.value = null;
  hoveredRectIdx.value = null;
  rectInteract.value = null;
  pickedHex.value = "";
  ocrText.value = "";
  extractMode.value = "ocr";
  extractUrl.value = null;
  ocrBusy.value = false;
  qrBusy.value = false;
  textDraft.value = null;
  bgImage.value = null;
  mosaicCache.clear();
  blurOffscreen = null;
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
