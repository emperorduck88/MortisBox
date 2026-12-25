import { computed, ref } from "vue";

export type ToolMode =
  | "select"
  | "rect"
  | "arrow"
  | "pen"
  | "mosaic"
  | "blur"
  | "step"
  | "text"
  | "eyedropper";

export type SelHandle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";
export type SelInteractKind = "new" | "move" | SelHandle;
export type RectInteractKind = "move" | SelHandle;

export interface ImageRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface DrawOp {
  tool: Exclude<ToolMode, "select" | "eyedropper">;
  color: string;
  lineWidth: number;
  fontSize?: number;
  stepNumber?: number;
  points: Array<{ x: number; y: number }>;
  text?: string;
}

export type HistoryAction =
  | { type: "push"; op: DrawOp }
  | {
      type: "update";
      index: number;
      before: Array<{ x: number; y: number }>;
      after: Array<{ x: number; y: number }>;
    }
  | {
      type: "sel";
      before: ImageRect;
      after: ImageRect;
    };

export interface PixelSample {
  natX: number;
  natY: number;
  r: number;
  g: number;
  b: number;
  hex: string;
}

interface MosaicCacheEntry {
  blockSize: number;
  cols: number;
  rows: number;
  data: Uint8ClampedArray;
}

export const ANNOTATION_COLORS = [
  "#ef4444",
  "#f59e0b",
  "#22c55e",
  "#3b82f6",
  "#ffffff",
  "#111827",
];
export const BRUSH_PRESETS = [2, 4, 8, 14];
export const FONT_PRESETS = [14, 18, 24, 32];

export interface UseImageAnnotationOptions {
  getImage: () => HTMLImageElement | null;
  getImageRect: () => ImageRect;
  isSelectionOnly?: () => boolean;
  /** When true (image editor mode), starting a new crop preserves existing annotations. */
  preserveOpsOnNewSelection?: boolean;
  /** When true (image editor mode), dragging inside a full-image selection in select mode starts a new crop drag. */
  cropDragInsideFullSelection?: boolean;
  /** When true (image editor mode), crop selection changes are recorded on the undo/redo stack. */
  trackSelectionHistory?: boolean;
  requestRender: () => void;
  onToolChanged?: () => void;
}

export function interpolatePoints(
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

export function getHandlePoints(box: ImageRect) {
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

export function getRectBounds(op: DrawOp): ImageRect | null {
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

export function getRectHandlePoints(box: ImageRect) {
  const handles = getHandlePoints(box);
  return handles.filter((h) => {
    if (h.key === "n" || h.key === "s") return box.w >= 24;
    if (h.key === "e" || h.key === "w") return box.h >= 24;
    return true;
  });
}

/**
 * Shared 2D Canvas annotation, crop selection, undo/redo, mosaic/blur, eyedropper,
 * magnifier, and native-resolution PNG export engine.
 * All coordinates (`sel`, `ops`, `textDraft`) are stored in image-local CSS space:
 * `[0..imageRect.w] × [0..imageRect.h]`.
 */
export function useImageAnnotation(options: UseImageAnnotationOptions) {
  const sel = ref<ImageRect | null>(null);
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
  // Local pointer coordinates relative to imageRect origin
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
    box: ImageRect;
    beforePoints: Array<{ x: number; y: number }>;
  } | null>(null);
  const pickedHex = ref("");
  const textDraft = ref<{ x: number; y: number; value: string } | null>(null);
  let textDraftOpenedAt = 0;
  let pendingSelBefore: ImageRect | null = null;
  let lastNudgeHistoryAt = 0;

  let probeCanvas: HTMLCanvasElement | null = null;
  let probeCtx: CanvasRenderingContext2D | null = null;
  const mosaicCache = new Map<number, MosaicCacheEntry>();
  let mosaicCacheW = 0;
  let mosaicCacheH = 0;
  let blurOffscreen: HTMLCanvasElement | null = null;

  const isCustomPickedColor = computed(
    () => Boolean(pickedHex.value) && !ANNOTATION_COLORS.includes(pickedHex.value)
  );

  const showSubBar = computed(
    () =>
      !options.isSelectionOnly?.() &&
      ["rect", "arrow", "pen", "mosaic", "blur", "step", "text", "eyedropper"].includes(
        tool.value
      )
  );

  const isCropped = computed(() => {
    const box = sel.value;
    const rect = options.getImageRect();
    if (!box || rect.w <= 0 || rect.h <= 0) return false;
    return box.x > 1 || box.y > 1 || box.w < rect.w - 2 || box.h < rect.h - 2;
  });

  const hasAnnotations = computed(() => ops.value.length > 0);

  function nextStepNumber(): number {
    let maxNum = 0;
    for (const op of ops.value) {
      if (op.tool === "step" && op.stepNumber && op.stepNumber > maxNum) {
        maxNum = op.stepNumber;
      }
    }
    return maxNum + 1;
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

  function sampleNativePixel(localX: number, localY: number): PixelSample | null {
    const img = options.getImage();
    const rect = options.getImageRect();
    if (!img || rect.w <= 0 || rect.h <= 0) return null;
    const natX = Math.min(
      img.naturalWidth - 1,
      Math.max(0, Math.round((localX * img.naturalWidth) / rect.w))
    );
    const natY = Math.min(
      img.naturalHeight - 1,
      Math.max(0, Math.round((localY * img.naturalHeight) / rect.h))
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

  function ensureMosaicSource(
    blockSize: number,
    imgW: number,
    imgH: number
  ): MosaicCacheEntry | null {
    const img = options.getImage();
    if (!img || imgW <= 0 || imgH <= 0) return null;
    if (Math.abs(imgW - mosaicCacheW) > 0.5 || Math.abs(imgH - mosaicCacheH) > 0.5) {
      mosaicCache.clear();
      mosaicCacheW = imgW;
      mosaicCacheH = imgH;
    }
    const key = Math.max(6, Math.round(blockSize));
    const cached = mosaicCache.get(key);
    if (cached) return cached;

    const cols = Math.max(1, Math.ceil(imgW / key));
    const rows = Math.max(1, Math.ceil(imgH / key));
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
    const img = options.getImage();
    if (!img) return null;
    const rawW = Math.max(32, Math.round(img.naturalWidth * 0.25));
    const rawH = Math.max(32, Math.round(img.naturalHeight * 0.25));
    const maxDim = Math.max(rawW, rawH);
    const capScale = maxDim > 720 ? 720 / maxDim : 1;
    const bw = Math.max(32, Math.round(rawW * capScale));
    const bh = Math.max(32, Math.round(rawH * capScale));
    const c = document.createElement("canvas");
    c.width = bw;
    c.height = bh;
    const bctx = c.getContext("2d");
    if (!bctx) return null;
    bctx.filter = "blur(4px)";
    // Overscale slightly to eliminate dark edge bleed from Gaussian blur
    bctx.drawImage(img, -4, -4, bw + 8, bh + 8);
    bctx.filter = "none";
    blurOffscreen = c;
    return c;
  }

  function invalidateImageCaches() {
    mosaicCache.clear();
    mosaicCacheW = 0;
    mosaicCacheH = 0;
    blurOffscreen = null;
  }

  function selectTool(next: ToolMode) {
    if (textDraft.value) {
      commitTextAnnotation();
    }
    tool.value = tool.value === next && next !== "select" ? "select" : next;
    if (tool.value !== "rect" && tool.value !== "select") {
      hoveredRectIdx.value = null;
      rectInteract.value = null;
    }
    options.onToolChanged?.();
    options.requestRender();
  }

  function clearOps() {
    ops.value = [];
    undoStack.value = [];
    redoStack.value = [];
    activeOp.value = null;
    hoveredRectIdx.value = null;
    rectInteract.value = null;
  }

  function selectFullImage() {
    const rect = options.getImageRect();
    if (rect.w <= 0 || rect.h <= 0) return;
    sel.value = { x: 0, y: 0, w: rect.w, h: rect.h };
    options.requestRender();
  }

  function isFullImageSelection(box: ImageRect, rect: ImageRect): boolean {
    return (
      box.x <= 1 &&
      box.y <= 1 &&
      box.w >= rect.w - 2 &&
      box.h >= rect.h - 2
    );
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
    if (options.isSelectionOnly?.() || (tool.value !== "rect" && tool.value !== "select")) {
      return null;
    }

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

    const edgeBand = 5;
    const inX = x >= box.x - edgeBand && x <= box.x + box.w + edgeBand;
    const inY = y >= box.y - edgeBand && y <= box.y + box.h + edgeBand;
    if (inX && Math.abs(y - box.y) <= edgeBand) return { kind: "n", cursor: "ns-resize" };
    if (inX && Math.abs(y - (box.y + box.h)) <= edgeBand) return { kind: "s", cursor: "ns-resize" };
    if (inY && Math.abs(x - box.x) <= edgeBand) return { kind: "w", cursor: "ew-resize" };
    if (inY && Math.abs(x - (box.x + box.w)) <= edgeBand) return { kind: "e", cursor: "ew-resize" };

    const rect = options.getImageRect();
    const allowMoveInside =
      (tool.value === "select" || Boolean(options.isSelectionOnly?.())) &&
      !(options.cropDragInsideFullSelection && isFullImageSelection(box, rect));
    if (
      allowMoveInside &&
      x >= box.x &&
      x <= box.x + box.w &&
      y >= box.y &&
      y <= box.y + box.h
    ) {
      return { kind: "move", cursor: "move" };
    }
    return null;
  }

  function drawRectHoverHandles(ctx: CanvasRenderingContext2D, op: DrawOp) {
    const box = getRectBounds(op);
    if (!box) return;
    ctx.save();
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

  function drawOperation(
    ctx: CanvasRenderingContext2D,
    op: DrawOp,
    imgW: number,
    imgH: number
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
      if (op.points.length === 1) {
        ctx.beginPath();
        ctx.arc(p0.x, p0.y, Math.max(1, op.lineWidth / 2), 0, Math.PI * 2);
        ctx.fill();
      } else {
        ctx.beginPath();
        ctx.moveTo(p0.x, p0.y);
        for (let i = 1; i < op.points.length; i++) {
          ctx.lineTo(op.points[i].x, op.points[i].y);
        }
        ctx.stroke();
      }
    } else if (op.tool === "mosaic") {
      const blockSize = Math.max(8, Math.round(6 + op.lineWidth * 1.4));
      const source = ensureMosaicSource(blockSize, imgW, imgH);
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
        ctx.drawImage(blurred, 0, 0, imgW, imgH);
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

  function drawMagnifier(
    ctx: CanvasRenderingContext2D,
    viewW: number,
    viewH: number,
    imageRect: ImageRect,
    showCondition: boolean
  ) {
    const img = options.getImage();
    if (!img || !pointerPos.value.inside || !showCondition) return;

    const lx = pointerPos.value.x;
    const ly = pointerPos.value.y;
    if (lx < 0 || ly < 0 || lx > imageRect.w || ly > imageRect.h) return;

    const sample = sampleNativePixel(lx, ly);
    if (!sample) return;

    const cx = imageRect.x + lx;
    const cy = imageRect.y + ly;

    const gridCells = 15;
    const half = Math.floor(gridCells / 2);
    const zoom = 8;
    const viewSize = gridCells * zoom;
    const pad = 6;
    const infoH = 44;
    const cardW = viewSize + pad * 2;
    const cardH = viewSize + pad * 2 + infoH;

    let cardX = cx + 18;
    let cardY = cy + 18;
    if (cardX + cardW + 8 > viewW) cardX = cx - cardW - 18;
    if (cardY + cardH + 8 > viewH) cardY = cy - cardH - 18;
    cardX = Math.max(8, Math.min(viewW - cardW - 8, cardX));
    cardY = Math.max(8, Math.min(viewH - cardH - 8, cardY));

    ctx.save();
    ctx.fillStyle = "rgba(16, 18, 24, 0.94)";
    ctx.strokeStyle = "rgba(255, 255, 255, 0.2)";
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.roundRect(cardX, cardY, cardW, cardH, 10);
    ctx.fill();
    ctx.stroke();

    const vx = cardX + pad;
    const vy = cardY + pad;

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

    const infoY = vy + viewSize + 6;
    ctx.fillStyle = sample.hex;
    ctx.fillRect(vx, infoY + 2, 12, 12);
    ctx.strokeStyle = "rgba(255,255,255,0.45)";
    ctx.lineWidth = 1;
    ctx.strokeRect(vx, infoY + 2, 12, 12);

    ctx.font = "600 11px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace";
    ctx.fillStyle = "#f8fafc";
    ctx.fillText(sample.hex, vx + 17, infoY + 12);

    ctx.font = "10px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace";
    ctx.fillStyle = "rgba(226, 232, 240, 0.78)";
    ctx.fillText(`(${sample.r},${sample.g},${sample.b})`, vx, infoY + 27);
    ctx.fillStyle = "rgba(148, 163, 184, 0.85)";
    ctx.fillText(`X:${sample.natX} Y:${sample.natY}`, vx, infoY + 39);
    ctx.restore();
  }

  function isSameRect(a: ImageRect, b: ImageRect): boolean {
    return (
      Math.abs(a.x - b.x) < 0.5 &&
      Math.abs(a.y - b.y) < 0.5 &&
      Math.abs(a.w - b.w) < 0.5 &&
      Math.abs(a.h - b.h) < 0.5
    );
  }

  function pushOp(op: DrawOp) {
    ops.value.push(op);
    undoStack.value.push({ type: "push", op });
    redoStack.value = [];
    lastNudgeHistoryAt = 0;
  }

  function undoOp() {
    const action = undoStack.value.pop();
    if (!action) return;
    if (action.type === "push") {
      ops.value.pop();
    } else if (action.type === "update") {
      const target = ops.value[action.index];
      if (target) {
        target.points = action.before.map((p) => ({ ...p }));
      }
    } else {
      sel.value = { ...action.before };
    }
    redoStack.value.push(action);
    if (hoveredRectIdx.value !== null && hoveredRectIdx.value >= ops.value.length) {
      hoveredRectIdx.value = null;
    }
    rectInteract.value = null;
    lastNudgeHistoryAt = 0;
    options.requestRender();
  }

  function redoOp() {
    const action = redoStack.value.pop();
    if (!action) return;
    if (action.type === "push") {
      ops.value.push(action.op);
    } else if (action.type === "update") {
      const target = ops.value[action.index];
      if (target) {
        target.points = action.after.map((p) => ({ ...p }));
      }
    } else {
      sel.value = { ...action.after };
    }
    undoStack.value.push(action);
    lastNudgeHistoryAt = 0;
    options.requestRender();
  }

  function openTextDraft(localX: number, localY: number) {
    if (textDraft.value) {
      commitTextAnnotation();
    }
    textDraftOpenedAt = performance.now();
    textDraft.value = { x: localX, y: localY, value: "" };
  }

  function shouldRefocusTextDraftOnBlur(): boolean {
    return performance.now() - textDraftOpenedAt < 200;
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
    options.requestRender();
  }

  function cancelTextDraft() {
    textDraft.value = null;
    options.requestRender();
  }

  function pickColorAt(localX: number, localY: number): PixelSample | null {
    const sample = sampleNativePixel(localX, localY);
    if (!sample) return null;
    pickedHex.value = sample.hex;
    strokeColor.value = sample.hex;
    options.onToolChanged?.();
    void navigator.clipboard?.writeText(sample.hex);
    options.requestRender();
    return sample;
  }

  function beginRectInteract(localX: number, localY: number): boolean {
    if (!sel.value) return false;
    const rectHit = hitTestRectAnnotations(localX, localY);
    if (!rectHit) return false;
    const targetOp = ops.value[rectHit.index];
    const box = targetOp ? getRectBounds(targetOp) : null;
    if (!targetOp || !box) return false;
    if (textDraft.value) commitTextAnnotation();
    hoveredRectIdx.value = rectHit.index;
    hoverCursor.value = rectHit.cursor;
    rectInteract.value = {
      index: rectHit.index,
      kind: rectHit.kind,
      pointerX: localX,
      pointerY: localY,
      box: { ...box },
      beforePoints: [
        { x: box.x, y: box.y },
        { x: box.x + box.w, y: box.y + box.h },
      ],
    };
    options.requestRender();
    return true;
  }

  function beginSelectionInteract(localX: number, localY: number): boolean {
    const hit = hitTestSelection(localX, localY);
    if (!hit || !sel.value) return false;
    if (textDraft.value) commitTextAnnotation();
    hoveredRectIdx.value = null;
    pendingSelBefore = options.trackSelectionHistory ? { ...sel.value } : null;
    selInteract.value = hit.kind;
    selOrigin.value = {
      pointerX: localX,
      pointerY: localY,
      x: sel.value.x,
      y: sel.value.y,
      w: sel.value.w,
      h: sel.value.h,
    };
    options.requestRender();
    return true;
  }

  function beginNewSelection(localX: number, localY: number, initialEmpty = false) {
    const rect = options.getImageRect();
    const cx = Math.max(0, Math.min(rect.w, localX));
    const cy = Math.max(0, Math.min(rect.h, localY));
    pendingSelBefore =
      options.trackSelectionHistory && sel.value ? { ...sel.value } : null;
    selInteract.value = "new";
    selOrigin.value = { pointerX: cx, pointerY: cy, x: cx, y: cy, w: 0, h: 0 };
    sel.value = initialEmpty ? null : { x: cx, y: cy, w: 0, h: 0 };
    if (!options.preserveOpsOnNewSelection) {
      clearOps();
    } else {
      hoveredRectIdx.value = null;
      rectInteract.value = null;
    }
    options.requestRender();
  }

  function finishSelectionInteract() {
    selInteract.value = null;
    if (options.trackSelectionHistory && pendingSelBefore && sel.value) {
      if (!isSameRect(pendingSelBefore, sel.value)) {
        undoStack.value.push({
          type: "sel",
          before: { ...pendingSelBefore },
          after: { ...sel.value },
        });
        redoStack.value = [];
        lastNudgeHistoryAt = 0;
      }
    }
    pendingSelBefore = null;
    options.requestRender();
  }

  function beginDrawOp(localX: number, localY: number) {
    if (tool.value === "select" || tool.value === "eyedropper" || tool.value === "text" || tool.value === "step") {
      return;
    }
    hoveredRectIdx.value = null;
    activeOp.value = {
      tool: tool.value,
      color: strokeColor.value,
      lineWidth: brushSize.value,
      points: [{ x: localX, y: localY }],
    };
    options.requestRender();
  }

  function updateRectDrag(localX: number, localY: number): boolean {
    const ri = rectInteract.value;
    if (!ri) return false;
    const rect = options.getImageRect();
    const targetOp = ops.value[ri.index];
    if (!targetOp) return true;
    const dx = localX - ri.pointerX;
    const dy = localY - ri.pointerY;
    const b = ri.box;

    if (ri.kind === "move") {
      const nx = Math.max(0, Math.min(rect.w - b.w, b.x + dx));
      const ny = Math.max(0, Math.min(rect.h - b.h, b.y + dy));
      targetOp.points = [
        { x: nx, y: ny },
        { x: nx + b.w, y: ny + b.h },
      ];
    } else {
      let x1 = b.x;
      let y1 = b.y;
      let x2 = b.x + b.w;
      let y2 = b.y + b.h;
      if (ri.kind.includes("w")) x1 = Math.max(0, Math.min(rect.w, b.x + dx));
      if (ri.kind.includes("e")) x2 = Math.max(0, Math.min(rect.w, b.x + b.w + dx));
      if (ri.kind.includes("n")) y1 = Math.max(0, Math.min(rect.h, b.y + dy));
      if (ri.kind.includes("s")) y2 = Math.max(0, Math.min(rect.h, b.y + b.h + dy));
      const nx = Math.min(x1, x2);
      const ny = Math.min(y1, y2);
      const nw = Math.max(4, Math.abs(x2 - x1));
      const nh = Math.max(4, Math.abs(y2 - y1));
      targetOp.points = [
        { x: nx, y: ny },
        { x: nx + nw, y: ny + nh },
      ];
    }
    options.requestRender();
    return true;
  }

  function updateSelectionDrag(localX: number, localY: number) {
    const rect = options.getImageRect();
    const cx = Math.max(0, Math.min(rect.w, localX));
    const cy = Math.max(0, Math.min(rect.h, localY));
    const o = selOrigin.value;
    const dx = cx - o.pointerX;
    const dy = cy - o.pointerY;

    if (selInteract.value === "new") {
      sel.value = {
        x: Math.min(o.pointerX, cx),
        y: Math.min(o.pointerY, cy),
        w: Math.abs(cx - o.pointerX),
        h: Math.abs(cy - o.pointerY),
      };
    } else if (selInteract.value === "move") {
      const nx = Math.max(0, Math.min(rect.w - o.w, o.x + dx));
      const ny = Math.max(0, Math.min(rect.h - o.h, o.y + dy));
      sel.value = { x: nx, y: ny, w: o.w, h: o.h };
    } else if (selInteract.value) {
      let x1 = o.x;
      let y1 = o.y;
      let x2 = o.x + o.w;
      let y2 = o.y + o.h;
      const k = selInteract.value;
      if (k.includes("w")) x1 = Math.max(0, Math.min(rect.w, o.x + dx));
      if (k.includes("e")) x2 = Math.max(0, Math.min(rect.w, o.x + o.w + dx));
      if (k.includes("n")) y1 = Math.max(0, Math.min(rect.h, o.y + dy));
      if (k.includes("s")) y2 = Math.max(0, Math.min(rect.h, o.y + o.h + dy));
      sel.value = {
        x: Math.min(x1, x2),
        y: Math.min(y1, y2),
        w: Math.max(4, Math.abs(x2 - x1)),
        h: Math.max(4, Math.abs(y2 - y1)),
      };
    }
    options.requestRender();
  }

  function finishRectInteract(): boolean {
    const ri = rectInteract.value;
    if (!ri) return false;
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
    options.requestRender();
    return true;
  }

  function finishActiveOp() {
    if (!activeOp.value) return;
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
    options.requestRender();
  }

  function nudgeSelection(dx: number, dy: number, resizeMode: boolean) {
    if (!sel.value || sel.value.w < 4 || sel.value.h < 4) return;
    const rect = options.getImageRect();
    const b = sel.value;
    const nextSel: ImageRect = resizeMode
      ? {
          x: b.x,
          y: b.y,
          w: Math.max(4, Math.min(rect.w - b.x, b.w + dx)),
          h: Math.max(4, Math.min(rect.h - b.y, b.h + dy)),
        }
      : {
          x: Math.max(0, Math.min(rect.w - b.w, b.x + dx)),
          y: Math.max(0, Math.min(rect.h - b.h, b.y + dy)),
          w: b.w,
          h: b.h,
        };
    if (options.trackSelectionHistory && !isSameRect(b, nextSel)) {
      const now = performance.now();
      const top = undoStack.value[undoStack.value.length - 1];
      if (top && top.type === "sel" && now - lastNudgeHistoryAt < 600) {
        top.after = { ...nextSel };
      } else {
        undoStack.value.push({
          type: "sel",
          before: { ...b },
          after: { ...nextSel },
        });
      }
      redoStack.value = [];
      lastNudgeHistoryAt = now;
    }
    sel.value = nextSel;
    options.requestRender();
  }

  function rescaleSpace(oldW: number, oldH: number, newW: number, newH: number) {
    if (oldW <= 1 || oldH <= 1 || newW <= 1 || newH <= 1) return;
    const sx = newW / oldW;
    const sy = newH / oldH;
    if (Math.abs(sx - 1) < 0.0005 && Math.abs(sy - 1) < 0.0005) return;
    const sr = Math.sqrt(sx * sy);

    if (sel.value) {
      sel.value = {
        x: sel.value.x * sx,
        y: sel.value.y * sy,
        w: sel.value.w * sx,
        h: sel.value.h * sy,
      };
    }

    const scaledOps = new Set<DrawOp>();
    const scaleOp = (op: DrawOp) => {
      if (scaledOps.has(op)) return;
      scaledOps.add(op);
      op.points = op.points.map((p) => ({ x: p.x * sx, y: p.y * sy }));
      op.lineWidth = Math.max(1, op.lineWidth * sr);
      if (op.fontSize !== undefined) {
        op.fontSize = Math.max(8, op.fontSize * sr);
      }
    };

    for (const op of ops.value) scaleOp(op);
    if (activeOp.value) scaleOp(activeOp.value);

    const scaleHistoryAction = (action: HistoryAction) => {
      if (action.type === "push") {
        scaleOp(action.op);
      } else if (action.type === "update") {
        action.before = action.before.map((p) => ({ x: p.x * sx, y: p.y * sy }));
        action.after = action.after.map((p) => ({ x: p.x * sx, y: p.y * sy }));
      } else {
        action.before = {
          x: action.before.x * sx,
          y: action.before.y * sy,
          w: action.before.w * sx,
          h: action.before.h * sy,
        };
        action.after = {
          x: action.after.x * sx,
          y: action.after.y * sy,
          w: action.after.w * sx,
          h: action.after.h * sy,
        };
      }
    };

    for (const action of undoStack.value) scaleHistoryAction(action);
    for (const action of redoStack.value) scaleHistoryAction(action);
    if (pendingSelBefore) {
      pendingSelBefore = {
        x: pendingSelBefore.x * sx,
        y: pendingSelBefore.y * sy,
        w: pendingSelBefore.w * sx,
        h: pendingSelBefore.h * sy,
      };
    }

    if (textDraft.value) {
      textDraft.value = {
        ...textDraft.value,
        x: textDraft.value.x * sx,
        y: textDraft.value.y * sy,
      };
    }

    mosaicCache.clear();
    mosaicCacheW = 0;
    mosaicCacheH = 0;
  }

  function exportSelectionNativePng(): {
    pngBase64: string;
    width: number;
    height: number;
    sx: number;
    sy: number;
  } | null {
    const img = options.getImage();
    const rect = options.getImageRect();
    if (!img || !sel.value || sel.value.w < 4 || sel.value.h < 4 || rect.w <= 0 || rect.h <= 0) {
      return null;
    }
    const natW = img.naturalWidth;
    const natH = img.naturalHeight;
    const scaleX = natW / rect.w;
    const scaleY = natH / rect.h;
    const sx = Math.max(0, Math.min(natW - 1, Math.round(sel.value.x * scaleX)));
    const sy = Math.max(0, Math.min(natH - 1, Math.round(sel.value.y * scaleY)));
    const sw = Math.max(1, Math.min(natW - sx, Math.round(sel.value.w * scaleX)));
    const sh = Math.max(1, Math.min(natH - sy, Math.round(sel.value.h * scaleY)));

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
      drawOperation(ctx, op, rect.w, rect.h);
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

  function resetAnnotationState() {
    sel.value = null;
    selInteract.value = null;
    pendingSelBefore = null;
    lastNudgeHistoryAt = 0;
    hoverCursor.value = "crosshair";
    tool.value = "select";
    clearOps();
    pickedHex.value = "";
    textDraft.value = null;
    pointerPos.value = { x: 0, y: 0, inside: false };
    invalidateImageCaches();
  }

  return {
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
    isCropped,
    hasAnnotations,
    nextStepNumber,
    sampleNativePixel,
    invalidateImageCaches,
    selectTool,
    clearOps,
    selectFullImage,
    isFullImageSelection,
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
    rescaleSpace,
    exportSelectionNativePng,
    resetAnnotationState,
  };
}
