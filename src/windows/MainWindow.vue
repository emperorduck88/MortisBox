<script setup lang="ts">
import {
  computed,
  defineAsyncComponent,
  nextTick,
  onBeforeUnmount,
  onMounted,
  ref,
  watch,
} from "vue";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { api, isTauriEnv } from "@/api/tauri";
import { useI18n } from "@/i18n";
import {
  cloneSettings,
  normalizeWorkspaceOrder,
  useAppStore,
} from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { formatBytes, formatDuration } from "@/utils/format";
import type {
  ImageEditRequest,
  NoteItem,
  RecordingDraft,
  TempOrphanItem,
  ThemeMode,
  WorkspaceNavTab,
} from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppModal from "@/components/ui/AppModal.vue";
import type { PreviewMediaPayload } from "@/components/ui/MediaLightbox.vue";

// Lazy-loaded so heavy optional surfaces incur zero JS/DOM overhead until opened
const ProxyView = defineAsyncComponent(() => import("@/views/ProxyView.vue"));
const ClipboardView = defineAsyncComponent(() => import("@/views/ClipboardView.vue"));
const NotesView = defineAsyncComponent(() => import("@/views/NotesView.vue"));
const RemindersView = defineAsyncComponent(() => import("@/views/RemindersView.vue"));
const MediaLibraryView = defineAsyncComponent(() => import("@/views/MediaLibraryView.vue"));
const QrCodeView = defineAsyncComponent(() => import("@/views/QrCodeView.vue"));
const StorageView = defineAsyncComponent(() => import("@/views/StorageView.vue"));
const SettingsView = defineAsyncComponent(() => import("@/views/SettingsView.vue"));
const MediaLightbox = defineAsyncComponent(() => import("@/components/ui/MediaLightbox.vue"));
const ImageEditorModal = defineAsyncComponent(
  () => import("@/components/ui/ImageEditorModal.vue")
);

const appStore = useAppStore();
const toast = useToastStore();
const { t } = useI18n();

const previewMedia = ref<PreviewMediaPayload | null>(null);
const editImageRequest = ref<ImageEditRequest | null>(null);
let unlistenScrollImage: (() => void) | undefined;
let scrollImageWaiting = false;

async function openScrollImage() {
  if (editImageRequest.value) {
    scrollImageWaiting = true;
    return;
  }
  const bytes = await api.takeScrollCapturePng().catch(() => null);
  if (!bytes?.byteLength) return;
  const originalPng = new Blob([bytes], { type: "image/png" });
  editImageRequest.value = {
    relPath: URL.createObjectURL(originalPng),
    originalPng,
    title: t("scroll.title"),
  };
}

watch(editImageRequest, (request, _, onCleanup) => {
  if (request?.originalPng) onCleanup(() => URL.revokeObjectURL(request.relPath));
});

function closeImageEditor() {
  editImageRequest.value = null;
  if (scrollImageWaiting) {
    scrollImageWaiting = false;
    void openScrollImage();
  }
}

const reminderDraftTitle = ref("");
const reminderDraftNoteId = ref<string | null>(null);
const showOrphanModal = ref(false);
const ocrResultText = ref("");
const extractResultMode = ref<"ocr" | "qr">("ocr");
const extractResultUrl = ref<string | null>(null);
const isMaximized = ref(false);
let unlistenResize: (() => void) | null = null;

const recordHotkeyLabel = computed(
  () =>
    appStore.settings.hotkeys.toggleScreenRecord ||
    appStore.settings.hotkeys.toggleAudioRecord ||
    ""
);

interface WorkspaceNavEntry {
  key: WorkspaceNavTab;
  label: string;
  icon: string;
}

const navItems = computed<WorkspaceNavEntry[]>(() => {
  const m = appStore.settings.modules;
  const defs: Record<
    WorkspaceNavTab,
    { label: string; icon: string; enabled: boolean }
  > = {
    clipboard: { label: t("nav.clipboard"), icon: "clipboard", enabled: m.clipboard },
    notes: { label: t("nav.notes"), icon: "note", enabled: m.notes },
    reminders: { label: t("nav.reminders"), icon: "bell", enabled: m.reminders },
    media: { label: t("nav.media"), icon: "media", enabled: true },
    qrcode: { label: t("nav.qrcode"), icon: "qrcode", enabled: m.qrcode },
    proxy: { label: t("nav.proxy"), icon: "network", enabled: m.proxy },
  };
  return normalizeWorkspaceOrder(appStore.settings.workspaceOrder)
    .filter((key) => defs[key].enabled)
    .map((key) => ({
      key,
      label: defs[key].label,
      icon: defs[key].icon,
    }));
});

interface NavDragState {
  key: WorkspaceNavTab;
  label: string;
  icon: string;
  isActive: boolean;
  fromIndex: number;
  targetIndex: number;
  rowPitch: number;
  floatLeft: number;
  floatTop: number;
  floatWidth: number;
  floatHeight: number;
  canceledOutside: boolean;
}

interface PendingNavDrag {
  item: WorkspaceNavEntry;
  pointerId: number;
  startX: number;
  startY: number;
  fromIndex: number;
  visibleKeys: WorkspaceNavTab[];
  itemMidYs: number[];
  rowPitch: number;
  itemTop: number;
  itemLeft: number;
  itemWidth: number;
  itemHeight: number;
  listTop: number;
  listBottom: number;
  listLeft: number;
  listRight: number;
  lastClientX: number;
  lastClientY: number;
  measured: boolean;
}

const DRAG_THRESHOLD_PX = 5;
const DRAG_CANCEL_MARGIN_X = 120;
const DRAG_AUTOSCROLL_EDGE_PX = 24;

const navListEl = ref<HTMLElement | null>(null);
const navButtonEls = new Map<WorkspaceNavTab, HTMLButtonElement>();
const navDrag = ref<NavDragState | null>(null);
let pendingNavDrag: PendingNavDrag | null = null;
let navAutoScrollRaf: number | null = null;
let suppressNextNavClick = false;
let suppressClickTimer: number | null = null;

function setNavButtonRef(key: WorkspaceNavTab, el: unknown) {
  if (el instanceof HTMLButtonElement) {
    navButtonEls.set(key, el);
  } else {
    navButtonEls.delete(key);
  }
}

function buildNextWorkspaceOrder(
  visibleKeys: readonly WorkspaceNavTab[],
  fromIndex: number,
  toIndex: number
): WorkspaceNavTab[] {
  const fullOrder = normalizeWorkspaceOrder(appStore.settings.workspaceOrder);
  const movedKey = visibleKeys[fromIndex];
  if (!movedKey || fromIndex === toIndex) return fullOrder;

  const withoutMoved = fullOrder.filter((k) => k !== movedKey);
  const visibleWithoutMoved = visibleKeys.filter((k) => k !== movedKey);

  if (toIndex >= visibleWithoutMoved.length) {
    const lastVisible = visibleWithoutMoved[visibleWithoutMoved.length - 1];
    const insertAt = lastVisible
      ? withoutMoved.indexOf(lastVisible) + 1
      : withoutMoved.length;
    withoutMoved.splice(insertAt, 0, movedKey);
  } else {
    const anchorKey = visibleWithoutMoved[toIndex];
    const insertAt = withoutMoved.indexOf(anchorKey);
    withoutMoved.splice(insertAt >= 0 ? insertAt : withoutMoved.length, 0, movedKey);
  }
  return withoutMoved;
}

async function commitWorkspaceReorder(nextOrder: WorkspaceNavTab[]) {
  try {
    await appStore.reorderWorkspaceTabs(nextOrder);
  } catch (err) {
    toast.error(t("settings.saveFailed", { err: String(err) }));
  }
}

function stopNavAutoScroll() {
  if (navAutoScrollRaf !== null) {
    cancelAnimationFrame(navAutoScrollRaf);
    navAutoScrollRaf = null;
  }
}

function updateNavDragFromPointer(clientX: number, clientY: number) {
  const pending = pendingNavDrag;
  const drag = navDrag.value;
  const listEl = navListEl.value;
  if (!pending || !drag || !listEl) return;

  pending.lastClientX = clientX;
  pending.lastClientY = clientY;

  const canceledOutside =
    clientX < pending.listLeft - DRAG_CANCEL_MARGIN_X ||
    clientX > pending.listRight + DRAG_CANCEL_MARGIN_X;

  const pointerContentY = clientY - pending.listTop + listEl.scrollTop;
  let target = pending.fromIndex;
  if (!canceledOutside) {
    for (let i = 0; i < pending.itemMidYs.length; i++) {
      if (i < pending.fromIndex && pointerContentY < pending.itemMidYs[i]) {
        target = i;
        break;
      }
      if (i > pending.fromIndex && pointerContentY > pending.itemMidYs[i]) {
        target = i;
      }
    }
  }

  const rawTop = pending.itemTop + (clientY - pending.startY);
  const minTop = pending.listTop - 4;
  const maxTop = pending.listBottom - pending.itemHeight + 4;
  drag.floatTop = Math.max(minTop, Math.min(maxTop, rawTop));
  drag.targetIndex = target;
  drag.canceledOutside = canceledOutside;
}

function stepNavAutoScroll() {
  navAutoScrollRaf = null;
  const pending = pendingNavDrag;
  const drag = navDrag.value;
  const listEl = navListEl.value;
  if (!pending || !drag || !listEl) return;
  if (listEl.scrollHeight <= listEl.clientHeight) return;

  let delta = 0;
  if (pending.lastClientY < pending.listTop + DRAG_AUTOSCROLL_EDGE_PX) {
    const ratio =
      (pending.listTop + DRAG_AUTOSCROLL_EDGE_PX - pending.lastClientY) /
      DRAG_AUTOSCROLL_EDGE_PX;
    delta = -Math.max(2, Math.min(10, Math.round(ratio * 8)));
  } else if (pending.lastClientY > pending.listBottom - DRAG_AUTOSCROLL_EDGE_PX) {
    const ratio =
      (pending.lastClientY - (pending.listBottom - DRAG_AUTOSCROLL_EDGE_PX)) /
      DRAG_AUTOSCROLL_EDGE_PX;
    delta = Math.max(2, Math.min(10, Math.round(ratio * 8)));
  }

  if (delta !== 0) {
    const prevScroll = listEl.scrollTop;
    listEl.scrollTop += delta;
    if (listEl.scrollTop !== prevScroll) {
      updateNavDragFromPointer(pending.lastClientX, pending.lastClientY);
    }
    navAutoScrollRaf = requestAnimationFrame(stepNavAutoScroll);
  }
}

function cleanupNavDrag() {
  stopNavAutoScroll();
  pendingNavDrag = null;
  navDrag.value = null;
  document.documentElement.classList.remove("nav-dragging");
  window.removeEventListener("pointermove", onNavPointerMove);
  window.removeEventListener("pointerup", onNavPointerUp);
  window.removeEventListener("pointercancel", onNavPointerCancel);
  window.removeEventListener("keydown", onNavDragKeyDown);
  window.removeEventListener("blur", onNavPointerCancel);
}

function activateNavDrag(e: PointerEvent) {
  const pending = pendingNavDrag;
  const listEl = navListEl.value;
  if (!pending || !listEl) return false;

  const listRect = listEl.getBoundingClientRect();
  const rects: DOMRect[] = [];
  for (const key of pending.visibleKeys) {
    const btn = navButtonEls.get(key);
    if (!btn) return false;
    rects.push(btn.getBoundingClientRect());
  }
  const sourceRect = rects[pending.fromIndex];
  if (!sourceRect) return false;

  pending.itemMidYs = rects.map(
    (r) => r.top - listRect.top + listEl.scrollTop + r.height / 2
  );
  pending.rowPitch =
    rects.length >= 2 ? rects[1].top - rects[0].top : sourceRect.height + 4;
  pending.itemTop = sourceRect.top;
  pending.itemLeft = sourceRect.left;
  pending.itemWidth = sourceRect.width;
  pending.itemHeight = sourceRect.height;
  pending.listTop = listRect.top;
  pending.listBottom = listRect.bottom;
  pending.listLeft = listRect.left;
  pending.listRight = listRect.right;
  pending.measured = true;

  document.documentElement.classList.add("nav-dragging");
  navDrag.value = {
    key: pending.item.key,
    label: pending.item.label,
    icon: pending.item.icon,
    isActive: appStore.activeTab === pending.item.key,
    fromIndex: pending.fromIndex,
    targetIndex: pending.fromIndex,
    rowPitch: pending.rowPitch,
    floatLeft: sourceRect.left,
    floatTop: sourceRect.top,
    floatWidth: sourceRect.width,
    floatHeight: sourceRect.height,
    canceledOutside: false,
  };
  updateNavDragFromPointer(e.clientX, e.clientY);
  return true;
}

function onNavPointerDown(
  e: PointerEvent,
  item: WorkspaceNavEntry,
  index: number
) {
  if (e.button !== 0 || navItems.value.length <= 1) return;
  cleanupNavDrag();
  pendingNavDrag = {
    item,
    pointerId: e.pointerId,
    startX: e.clientX,
    startY: e.clientY,
    fromIndex: index,
    visibleKeys: navItems.value.map((x) => x.key),
    itemMidYs: [],
    rowPitch: 40,
    itemTop: 0,
    itemLeft: 0,
    itemWidth: 0,
    itemHeight: 0,
    listTop: 0,
    listBottom: 0,
    listLeft: 0,
    listRight: 0,
    lastClientX: e.clientX,
    lastClientY: e.clientY,
    measured: false,
  };
  window.addEventListener("pointermove", onNavPointerMove);
  window.addEventListener("pointerup", onNavPointerUp);
  window.addEventListener("pointercancel", onNavPointerCancel);
  window.addEventListener("keydown", onNavDragKeyDown);
  window.addEventListener("blur", onNavPointerCancel);
}

function onNavPointerMove(e: PointerEvent) {
  const pending = pendingNavDrag;
  if (!pending || e.pointerId !== pending.pointerId) return;

  if (!pending.measured) {
    if (Math.hypot(e.clientX - pending.startX, e.clientY - pending.startY) < DRAG_THRESHOLD_PX) {
      return;
    }
    if (!activateNavDrag(e)) {
      cleanupNavDrag();
      return;
    }
  } else {
    updateNavDragFromPointer(e.clientX, e.clientY);
  }

  const listEl = navListEl.value;
  if (
    listEl &&
    listEl.scrollHeight > listEl.clientHeight &&
    (e.clientY < pending.listTop + DRAG_AUTOSCROLL_EDGE_PX ||
      e.clientY > pending.listBottom - DRAG_AUTOSCROLL_EDGE_PX)
  ) {
    if (navAutoScrollRaf === null) {
      navAutoScrollRaf = requestAnimationFrame(stepNavAutoScroll);
    }
  } else {
    stopNavAutoScroll();
  }
}

function onNavPointerUp(e: PointerEvent) {
  const pending = pendingNavDrag;
  if (!pending || e.pointerId !== pending.pointerId) return;
  const drag = navDrag.value;
  if (drag) {
    suppressNextNavClick = true;
    if (suppressClickTimer !== null) window.clearTimeout(suppressClickTimer);
    suppressClickTimer = window.setTimeout(() => {
      suppressNextNavClick = false;
      suppressClickTimer = null;
    }, 0);
    const { fromIndex, targetIndex, canceledOutside } = drag;
    const visibleKeys = pending.visibleKeys;
    cleanupNavDrag();
    if (!canceledOutside && targetIndex !== fromIndex) {
      const nextOrder = buildNextWorkspaceOrder(visibleKeys, fromIndex, targetIndex);
      void commitWorkspaceReorder(nextOrder);
    }
    return;
  }
  cleanupNavDrag();
}

function onNavPointerCancel() {
  if (navDrag.value) {
    suppressNextNavClick = true;
    if (suppressClickTimer !== null) window.clearTimeout(suppressClickTimer);
    suppressClickTimer = window.setTimeout(() => {
      suppressNextNavClick = false;
      suppressClickTimer = null;
    }, 0);
  }
  cleanupNavDrag();
}

function onNavDragKeyDown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    e.preventDefault();
    onNavPointerCancel();
  }
}

function onNavItemClick(key: WorkspaceNavTab) {
  if (suppressNextNavClick) {
    suppressNextNavClick = false;
    return;
  }
  appStore.activeTab = key;
}

function onNavItemKeyDown(e: KeyboardEvent, key: WorkspaceNavTab, index: number) {
  if (
    !e.altKey ||
    e.ctrlKey ||
    e.metaKey ||
    e.shiftKey ||
    (e.key !== "ArrowUp" && e.key !== "ArrowDown")
  ) {
    return;
  }
  const delta = e.key === "ArrowUp" ? -1 : 1;
  const targetIndex = index + delta;
  if (targetIndex < 0 || targetIndex >= navItems.value.length) return;
  e.preventDefault();
  const visibleKeys = navItems.value.map((x) => x.key);
  const nextOrder = buildNextWorkspaceOrder(visibleKeys, index, targetIndex);
  void commitWorkspaceReorder(nextOrder);
  void nextTick(() => {
    navButtonEls.get(key)?.focus();
  });
}

function getNavItemStyle(index: number): Record<string, string> | undefined {
  const drag = navDrag.value;
  if (!drag) return undefined;
  if (index === drag.fromIndex) {
    const offset = (drag.targetIndex - drag.fromIndex) * drag.rowPitch;
    return {
      transform: `translate3d(0, ${offset}px, 0)`,
      transition: "transform 160ms cubic-bezier(0.2, 0, 0, 1)",
    };
  }
  let offset = 0;
  if (
    drag.fromIndex < drag.targetIndex &&
    index > drag.fromIndex &&
    index <= drag.targetIndex
  ) {
    offset = -drag.rowPitch;
  } else if (
    drag.fromIndex > drag.targetIndex &&
    index >= drag.targetIndex &&
    index < drag.fromIndex
  ) {
    offset = drag.rowPitch;
  }
  return {
    transform: `translate3d(0, ${offset}px, 0)`,
    transition: "transform 160ms cubic-bezier(0.2, 0, 0, 1)",
  };
}

watch(
  () => navItems.value.map((x) => x.key).join(","),
  () => {
    if (navDrag.value) {
      cleanupNavDrag();
    }
  }
);

const activeTheme = computed<Exclude<ThemeMode, "system">>(() => {
  const selected = appStore.settings.theme;
  if (selected !== "system") return selected;
  return typeof window !== "undefined" && window.matchMedia("(prefers-color-scheme: light)").matches
    ? "light"
    : "dark";
});

const nextTheme = computed<Exclude<ThemeMode, "system">>(() => {
  if (activeTheme.value === "dark") return "light";
  if (activeTheme.value === "light") return "mint";
  return "dark";
});

const themeShortcutIcon = computed(() => {
  if (nextTheme.value === "mint") return "tree";
  return nextTheme.value === "dark" ? "moon" : "sun";
});

const themeShortcutTitle = computed(() => {
  if (nextTheme.value === "dark") return t("nav.themeNextDark");
  if (nextTheme.value === "mint") return t("nav.themeNextMint");
  return t("nav.themeNextLight");
});

onMounted(async () => {
  if (isTauriEnv()) {
    unlistenScrollImage = await getCurrentWebviewWindow().listen("scroll-image-ready", openScrollImage);
    void openScrollImage();
  }
  await appStore.bootstrap();
  if (appStore.tempOrphans.length > 0) {
    showOrphanModal.value = true;
  }
  if (isTauriEnv()) {
    try {
      const win = getCurrentWindow();
      isMaximized.value = await win.isMaximized();
      unlistenResize = await win.onResized(async () => {
        try {
          isMaximized.value = await win.isMaximized();
        } catch {
          // ignore
        }
      });
    } catch {
      // ignore
    }
  }
});

onBeforeUnmount(() => {
  unlistenScrollImage?.();
  unlistenResize?.();
  cleanupNavDrag();
  if (suppressClickTimer !== null) {
    window.clearTimeout(suppressClickTimer);
    suppressClickTimer = null;
  }
});

async function minimizeWindow() {
  if (!isTauriEnv()) return;
  await getCurrentWindow().minimize();
}

async function toggleMaximizeWindow() {
  if (!isTauriEnv()) return;
  const win = getCurrentWindow();
  await win.toggleMaximize();
  isMaximized.value = await win.isMaximized();
}

async function closeWindow() {
  if (!isTauriEnv()) return;
  await getCurrentWindow().close();
}

async function quickToggleTheme() {
  try {
    const next = cloneSettings(appStore.settings);
    next.theme = nextTheme.value;
    await appStore.updateSettings(next);
  } catch (err) {
    toast.error(t("main.themeSwitchFailed", { err: String(err) }));
  }
}

async function triggerScreenshot() {
  try {
    await api.startScreenshotCapture();
  } catch (err) {
    toast.error(t("main.screenshotStartFailed", { err: String(err) }));
  }
}

async function triggerRecorder(mode: "screen" | "audio") {
  try {
    await api.openRecorderBar(mode);
  } catch (err) {
    toast.error(t("main.recorderOpenFailed", { err: String(err) }));
  }
}

function createReminderFromText(text: string) {
  reminderDraftTitle.value = text;
  reminderDraftNoteId.value = null;
  appStore.activeTab = "reminders";
}

function createReminderFromNote(note: NoteItem) {
  reminderDraftTitle.value =
    note.title || note.content.slice(0, 60) || t("main.noteReminderFallback");
  reminderDraftNoteId.value = note.id;
  appStore.activeTab = "reminders";
}

function clearReminderDraft() {
  reminderDraftTitle.value = "";
  reminderDraftNoteId.value = null;
}

function extractDataUrlBase64(val: string): string | null {
  const match = val.match(/^data:[^;]+;base64,(.+)$/);
  return match ? match[1] : null;
}

async function handleLightboxOcr(relPath: string) {
  try {
    const b64 = extractDataUrlBase64(relPath);
    const res = b64
      ? await api.runNativeOcrOnBase64(b64)
      : await api.runNativeOcrOnFile(relPath);
    if (res.text) {
      extractResultMode.value = "ocr";
      extractResultUrl.value = null;
      ocrResultText.value = res.text;
      toast.success(t("main.ocrDone", { engine: res.engine }));
    } else {
      toast.warning(t("main.ocrEmpty"));
    }
  } catch (err) {
    toast.error(t("main.ocrFailed", { err: String(err) }));
  }
}

async function handleScanQr(relPath: string) {
  try {
    const b64 = extractDataUrlBase64(relPath);
    const res = b64
      ? await api.decodeQrFromBase64(b64)
      : await api.decodeQrFromFile(relPath);
    if (res.text) {
      extractResultMode.value = "qr";
      extractResultUrl.value = res.url ?? null;
      ocrResultText.value = res.text;
      toast.success(t("main.qrDone"));
    } else {
      toast.warning(t("main.qrEmpty"));
    }
  } catch (err) {
    toast.error(t("main.qrFailed", { err: String(err) }));
  }
}

async function openExtractResultUrl() {
  if (!extractResultUrl.value) return;
  try {
    await api.openUrlInBrowser(extractResultUrl.value);
  } catch (err) {
    toast.error(t("clipboard.openUrlFailed", { err: String(err) }));
  }
}

async function handleLightboxPin(relPath: string) {
  try {
    const b64 = extractDataUrlBase64(relPath);
    if (b64) {
      await api.openPinFromBase64(b64);
    } else {
      await api.openPinFromFile(relPath);
    }
  } catch (err) {
    toast.error(t("main.pinFailed", { err: String(err) }));
  }
}

async function triggerDeskpin() {
  try {
    await api.toggleDeskpinPicker(true);
  } catch (err) {
    toast.error(t("main.deskpinFailed", { err: String(err) }));
  }
}

async function handleLightboxReveal(relPath: string) {
  try {
    await api.openFolderInExplorer(relPath);
  } catch (err) {
    toast.error(t("main.revealFailed", { err: String(err) }));
  }
}

async function handleLightboxEditVideo(draft: RecordingDraft) {
  try {
    await api.openMediaEditor(draft);
  } catch (err) {
    toast.error(t("media.importFailed", { err: String(err) }));
  }
}

async function chooseInitialDataRoot() {
  const selected = await openFileDialog({ directory: true, multiple: false });
  if (!selected || Array.isArray(selected)) return;
  appStore.storageInit = await api.setDataRoot(selected, false);
  toast.success(t("main.dataRootSet"));
}

async function useSuggestedFallbackRoot() {
  const fallback = appStore.storageInit?.suggestedFallbackRoot;
  if (!fallback) return;
  appStore.storageInit = await api.setDataRoot(fallback, false);
  toast.success(t("main.fallbackRootSet"));
}

async function recoverOrphan(item: TempOrphanItem) {
  showOrphanModal.value = false;
  await api.openMediaEditor({
    sessionId: item.id,
    mode: item.kind === "recording" ? "screen" : "audio",
    tempRelPath: item.relPath,
    byteSize: item.byteSize,
    durationMs: item.durationMs,
    width: item.width,
    height: item.height,
    fps: item.fps,
    hasAudio: true,
  });
}

async function discardOrphan(item: TempOrphanItem) {
  await api.discardTempFile(item.relPath);
  appStore.tempOrphans = appStore.tempOrphans.filter((x) => x.id !== item.id);
  if (appStore.tempOrphans.length === 0) showOrphanModal.value = false;
}

async function copyOcrResult() {
  try {
    await navigator.clipboard?.writeText(ocrResultText.value);
    toast.success(t("main.ocrCopied"));
    ocrResultText.value = "";
  } catch (err) {
    toast.error(t("clipboard.copyFailed", { err: String(err) }));
  }
}
</script>

<template>
  <div class="w-full h-full app-surface flex overflow-hidden border border-[var(--border-subtle)]">
    <!-- Wide labeled Apple / Bear style sidebar -->
    <aside class="w-[208px] shrink-0 app-sidebar flex flex-col min-h-0 overflow-hidden px-3.5 py-3 select-none">
      <!-- Brand & quick window toggles (draggable header area) -->
      <div
        data-tauri-drag-region
        class="shrink-0 flex items-center justify-between px-1.5 pb-3"
        @dblclick.self="toggleMaximizeWindow"
      >
          <div data-tauri-drag-region class="flex items-center gap-1.5">
            <img
              src="/logo.png"
              alt="MortisBox"
              draggable="false"
              class="w-[29px] h-[29px] object-contain shrink-0 pointer-events-none"
            />
            <span
              data-tauri-drag-region
              class="text-[15px] font-bold tracking-tight text-[var(--text-primary)]"
            >
              MortisBox
            </span>
          </div>
          <div class="flex items-center gap-0.5">
            <button
              type="button"
              class="p-1.5 rounded-lg text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] transition-colors cursor-pointer"
              :title="themeShortcutTitle"
              @click="quickToggleTheme"
            >
              <AppIcon :name="themeShortcutIcon" :size="15" />
            </button>
          </div>
      </div>

      <!-- Quick Capture Actions (fixed, non-scrolling) -->
      <div
        v-if="
          appStore.settings.modules.screenshot ||
          appStore.settings.modules.screenRecorder ||
          appStore.settings.modules.audioRecorder ||
          appStore.supportsDeskpin
        "
        class="shrink-0 space-y-2 pb-3.5"
      >
          <div class="px-2 text-[11.5px] font-semibold tracking-wide text-[var(--text-muted)]">
            {{ t("nav.quickCapture") }}
          </div>
          <div class="grid grid-cols-2 gap-2">
            <button
              v-if="appStore.settings.modules.screenshot"
              type="button"
              class="min-h-[68px] flex flex-col items-center justify-center gap-1 py-2 px-2 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] hover:border-[var(--accent)]/50 hover:bg-[var(--bg-hover)] text-[var(--text-primary)] transition-all cursor-pointer"
              style="box-shadow: var(--shadow-card)"
              :title="t('nav.regionScreenshotTitle', { hk: appStore.settings.hotkeys.screenshot || t('nav.noHotkey') })"
              @click="triggerScreenshot"
            >
              <AppIcon name="camera" :size="18" :filled="true" class="text-[var(--accent)]" />
              <span class="text-[13px] font-semibold">{{ t("nav.screenshot") }}</span>
              <span class="h-[13px] flex items-center text-[11px] font-mono text-[var(--text-muted)] leading-none">
                {{ appStore.settings.hotkeys.screenshot || "\u00A0" }}
              </span>
            </button>

            <button
              v-if="appStore.settings.modules.screenRecorder || appStore.settings.modules.audioRecorder"
              type="button"
              class="min-h-[68px] flex flex-col items-center justify-center gap-1 py-2 px-2 rounded-xl border transition-all cursor-pointer"
              :class="
                appStore.recordingState.active
                  ? 'bg-[var(--danger)]/15 border-[var(--danger)]/50 text-[var(--danger)]'
                  : 'bg-[var(--bg-surface)] border-[var(--border-subtle)] hover:border-[var(--accent)]/50 hover:bg-[var(--bg-hover)] text-[var(--text-primary)]'
              "
              style="box-shadow: var(--shadow-card)"
              :title="t('nav.openRecorderTitle', { hk: recordHotkeyLabel || t('nav.screenOrAudio') })"
              @click="triggerRecorder('screen')"
            >
              <AppIcon
                :name="appStore.recordingState.mode === 'audio' ? 'mic' : 'video'"
                :size="18"
                :filled="true"
                :class="appStore.recordingState.active ? 'animate-pulse text-[var(--danger)]' : 'text-[var(--accent)]'"
              />
              <span class="text-[13px] font-semibold truncate max-w-full">
                {{
                  appStore.recordingState.active
                    ? formatDuration(appStore.recordingState.elapsedMs)
                    : t("nav.record")
                }}
              </span>
              <span class="h-[13px] flex items-center text-[11px] font-mono text-[var(--text-muted)] leading-none">
                {{
                  appStore.recordingState.active
                    ? appStore.recordingState.mode === "audio"
                      ? t("nav.recordingAudio")
                      : t("nav.recordingScreen")
                    : recordHotkeyLabel || "\u00A0"
                }}
              </span>
            </button>
          </div>

          <button
            v-if="appStore.supportsDeskpin"
            type="button"
            class="w-full flex items-center justify-between px-3 py-2 rounded-xl border bg-[var(--bg-surface)] border-[var(--border-subtle)] hover:border-[var(--accent)]/50 hover:bg-[var(--bg-hover)] text-[var(--text-primary)] text-[13px] transition-all cursor-pointer"
            style="box-shadow: var(--shadow-card)"
            :title="t('nav.deskpinTitle', { hk: appStore.settings.hotkeys.deskpin || t('nav.noHotkey') })"
            @click="triggerDeskpin"
          >
            <span class="inline-flex items-center gap-2 font-medium">
              <AppIcon name="window-pin" :size="15" class="text-[var(--accent)]" />
              <span>{{ t("nav.deskpin") }}</span>
            </span>
            <span class="text-[11px] font-mono text-[var(--text-muted)]">
              {{ appStore.settings.hotkeys.deskpin || "" }}
            </span>
          </button>

          <button
            v-if="appStore.supportsScrollReverse && appStore.settings.modules.scrollReverse"
            type="button"
            class="w-full flex items-center justify-between px-3 py-2 rounded-xl border text-[13px] transition-colors cursor-pointer"
            :class="
              appStore.settings.scrollReverse.enabled
                ? 'bg-[var(--accent-soft)] border-[var(--accent)]/40 text-[var(--accent)] font-medium'
                : 'bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
            "
            @click="appStore.toggleScrollReverse()"
          >
            <span class="inline-flex items-center gap-2">
              <AppIcon name="mouse" :size="15" />
              <span>{{ t("nav.scrollReverse") }}</span>
            </span>
            <span class="text-[11.5px]">
              {{ appStore.settings.scrollReverse.enabled ? t("nav.on") : t("nav.off") }}
            </span>
          </button>
      </div>

      <!-- Workspace Navigation (scrollable middle section) -->
      <div class="flex-1 min-h-0 flex flex-col">
        <div class="shrink-0 px-2 pb-1.5 text-[11.5px] font-semibold tracking-wide text-[var(--text-muted)]">
          {{ t("nav.workspace") }}
        </div>
        <div
          ref="navListEl"
          class="flex-1 min-h-0 overflow-y-auto space-y-1 pr-0.5 -mr-0.5"
        >
          <button
            v-for="(item, index) in navItems"
            :key="item.key"
            :ref="(el) => setNavButtonRef(item.key, el)"
            type="button"
            class="group w-full flex items-center gap-2.5 px-3 py-2 rounded-[10px] text-[14px] transition-colors cursor-pointer"
            :class="[
              navDrag?.key === item.key
                ? 'bg-[var(--accent-soft)]/25 pointer-events-none'
                : appStore.activeTab === item.key
                  ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-semibold'
                  : navDrag
                    ? 'text-[var(--text-secondary)] font-medium'
                    : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] font-medium',
            ]"
            :style="[
              getNavItemStyle(index),
              navDrag?.key === item.key
                ? {
                    outline: '1px dashed color-mix(in srgb, var(--accent) 45%, transparent)',
                    outlineOffset: '-1px',
                  }
                : undefined,
            ]"
            @pointerdown="onNavPointerDown($event, item, index)"
            @click="onNavItemClick(item.key)"
            @keydown="onNavItemKeyDown($event, item.key, index)"
          >
            <AppIcon
              :name="item.icon"
              :size="17"
              :filled="appStore.activeTab === item.key"
              :class="navDrag?.key === item.key ? 'opacity-0' : ''"
            />
            <span
              class="flex-1 text-left truncate"
              :class="navDrag?.key === item.key ? 'opacity-0' : ''"
            >
              {{ item.label }}
            </span>
            <span
              v-if="item.key === 'proxy' && appStore.proxyRunning"
              class="w-2 h-2 rounded-full bg-[var(--success)] shrink-0 shadow-[0_0_0_2px_var(--bg-sidebar)]"
              :class="navDrag?.key === item.key ? 'opacity-0' : ''"
            />
          </button>
        </div>
      </div>

      <!-- Floating dragged workspace item preview -->
      <Teleport to="body">
        <div
          v-if="navDrag"
          class="fixed z-50 pointer-events-none flex items-center gap-2.5 px-3 py-2 rounded-[10px] text-[14px] ring-1 ring-inset ring-[var(--accent)]/45 bg-[var(--bg-surface)] transition-opacity duration-100"
          :class="[
            navDrag.isActive
              ? 'text-[var(--accent)] font-semibold'
              : 'text-[var(--text-primary)] font-medium',
            navDrag.canceledOutside ? 'opacity-55' : 'opacity-100',
          ]"
          :style="{
            left: `${navDrag.floatLeft}px`,
            top: `${navDrag.floatTop}px`,
            width: `${navDrag.floatWidth}px`,
            height: `${navDrag.floatHeight}px`,
            boxShadow: 'var(--shadow-popover)',
          }"
        >
          <AppIcon :name="navDrag.icon" :size="17" :filled="navDrag.isActive" />
          <span class="flex-1 text-left truncate">{{ navDrag.label }}</span>
          <span
            v-if="navDrag.key === 'proxy' && appStore.proxyRunning"
            class="w-2 h-2 rounded-full bg-[var(--success)] shrink-0 shadow-[0_0_0_2px_var(--bg-surface)]"
          />
        </div>
      </Teleport>

      <!-- Bottom System Navigation -->
      <div class="shrink-0 space-y-1 pt-2.5 mt-2 border-t border-[var(--border-subtle)]">
        <button
          type="button"
          class="w-full flex items-center gap-2.5 px-3 py-2 rounded-[10px] text-[13.5px] transition-colors cursor-pointer"
          :class="
            appStore.activeTab === 'storage'
              ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-semibold'
              : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] font-medium'
          "
          @click="appStore.activeTab = 'storage'"
        >
          <AppIcon name="storage" :size="16" :filled="appStore.activeTab === 'storage'" />
          <span>{{ t("nav.storage") }}</span>
        </button>
        <button
          type="button"
          class="w-full flex items-center justify-between gap-2 px-3 py-2 rounded-[10px] text-[13.5px] transition-colors cursor-pointer"
          :class="
            appStore.activeTab === 'settings'
              ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-semibold'
              : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] font-medium'
          "
          @click="appStore.activeTab = 'settings'"
        >
          <span class="flex items-center gap-2.5 min-w-0">
            <AppIcon name="settings" :size="16" :filled="appStore.activeTab === 'settings'" />
            <span class="truncate">{{ t("nav.settings") }}</span>
          </span>
          <span
            v-if="appStore.updateStatus.badgeVisible"
            class="w-2 h-2 rounded-full bg-[var(--danger)] shrink-0 shadow-[0_0_0_2px_var(--bg-sidebar)]"
          />
        </button>
      </div>
    </aside>

    <!-- Right pane: integrated frameless drag bar + main workspace canvas -->
    <div class="flex-1 flex flex-col min-w-0 min-h-0 bg-[var(--bg-base)]">
      <div
        data-tauri-drag-region
        class="h-8 shrink-0 flex items-center justify-end select-none"
        @dblclick.self="toggleMaximizeWindow"
      >
        <div class="flex items-center h-full">
          <button
            type="button"
            :title="t('nav.alwaysOnTop')"
            class="w-10 h-full flex items-center justify-center transition-colors cursor-pointer"
            :class="
              appStore.settings.alwaysOnTop
                ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
            "
            @click="appStore.toggleAlwaysOnTop()"
          >
            <AppIcon
              name="window-front"
              :size="13"
              :filled="appStore.settings.alwaysOnTop"
            />
          </button>
          <button
            type="button"
            :title="t('common.minimize')"
            class="w-10 h-full flex items-center justify-center text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] transition-colors cursor-pointer"
            @click="minimizeWindow"
          >
            <AppIcon name="win-min" :size="11" />
          </button>
          <button
            type="button"
            :title="isMaximized ? t('common.restoreWindow') : t('common.maximize')"
            class="w-10 h-full flex items-center justify-center text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] transition-colors cursor-pointer"
            @click="toggleMaximizeWindow"
          >
            <AppIcon :name="isMaximized ? 'win-restore' : 'win-max'" :size="11" />
          </button>
          <button
            type="button"
            :title="t('common.close')"
            class="w-11 h-full flex items-center justify-center text-[var(--text-secondary)] hover:bg-[var(--danger)] hover:text-white transition-colors cursor-pointer"
            @click="closeWindow"
          >
            <AppIcon name="win-close" :size="11" />
          </button>
        </div>
      </div>

      <main class="flex-1 px-6 pt-1 pb-5 min-w-0 min-h-0 overflow-hidden bg-[var(--bg-base)]">
        <ClipboardView
          v-if="appStore.activeTab === 'clipboard'"
          @preview="previewMedia = $event"
          @edit-image="editImageRequest = $event"
          @create-reminder-from-text="createReminderFromText"
          @scan-qr="handleScanQr"
        />
        <NotesView
          v-else-if="appStore.activeTab === 'notes'"
          @preview="previewMedia = $event"
          @edit-image="editImageRequest = $event"
          @create-reminder-from-note="createReminderFromNote"
        />
        <RemindersView
          v-else-if="appStore.activeTab === 'reminders'"
          :draft-title="reminderDraftTitle"
          :draft-note-id="reminderDraftNoteId"
          @clear-draft="clearReminderDraft"
        />
        <MediaLibraryView
          v-else-if="appStore.activeTab === 'media'"
          @preview="previewMedia = $event"
          @edit-image="editImageRequest = $event"
          @ocr="handleLightboxOcr"
        />
        <ProxyView
          v-else-if="appStore.activeTab === 'proxy' && appStore.settings.modules.proxy"
          @preview="previewMedia = $event"
          @edit-image="editImageRequest = $event"
        />
        <StorageView v-else-if="appStore.activeTab === 'storage'" />
        <SettingsView v-else-if="appStore.activeTab === 'settings'" />
        <KeepAlive>
          <QrCodeView v-if="appStore.activeTab === 'qrcode'" />
        </KeepAlive>
      </main>
    </div>

    <!-- Lightweight media lightbox -->
    <MediaLightbox
      v-if="previewMedia"
      :media="previewMedia"
      @close="previewMedia = null"
      @edit="editImageRequest = $event"
      @edit-video="handleLightboxEditVideo"
      @ocr="handleLightboxOcr"
      @scan-qr="handleScanQr"
      @pin="handleLightboxPin"
      @open-external="handleLightboxReveal"
    />

    <!-- Shared image annotation & crop editor -->
    <ImageEditorModal
      v-if="editImageRequest"
      :request="editImageRequest"
      :initial-fit-width="Boolean(editImageRequest.originalPng)"
      @close="closeImageEditor"
    />

    <!-- OCR / QR quick result modal -->
    <AppModal
      :open="Boolean(ocrResultText)"
      :title="extractResultMode === 'qr' ? t('main.qrModalTitle') : t('main.ocrModalTitle')"
      z-class="z-[80]"
      @close="ocrResultText = ''"
    >
      <textarea
        v-model="ocrResultText"
        rows="8"
        class="w-full p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[14px] leading-relaxed selectable outline-none"
      />
      <template #footer>
        <AppButton size="sm" @click="ocrResultText = ''">
          {{ t("common.close") }}
        </AppButton>
        <AppButton
          v-if="extractResultUrl"
          size="sm"
          @click="openExtractResultUrl"
        >
          <AppIcon name="external-link" :size="14" /> {{ t("main.openLink") }}
        </AppButton>
        <AppButton size="sm" variant="primary" @click="copyOcrResult">
          {{ t("main.copyText") }}
        </AppButton>
      </template>
    </AppModal>

    <!-- First-run read-only install directory prompt -->
    <AppModal
      :open="Boolean(appStore.storageInit?.needsUserSelection)"
      :title="t('main.selectDataRootTitle')"
      :closable="false"
    >
      <div class="space-y-3 text-[14px] text-[var(--text-secondary)]">
        <p>{{ t("main.selectDataRootDesc") }}</p>
        <div class="p-3 rounded-xl bg-[var(--bg-elevated)] font-mono text-[12.5px] text-[var(--text-primary)]">
          {{ t("main.suggestedRoot", { path: appStore.storageInit?.suggestedFallbackRoot || "" }) }}
        </div>
      </div>
      <template #footer>
        <AppButton size="sm" @click="chooseInitialDataRoot">{{ t("main.chooseFolder") }}</AppButton>
        <AppButton size="sm" variant="primary" @click="useSuggestedFallbackRoot">
          {{ t("main.useSuggested") }}
        </AppButton>
      </template>
    </AppModal>

    <!-- Uncommitted temp recording recovery prompt -->
    <AppModal
      :open="showOrphanModal && appStore.tempOrphans.length > 0"
      :title="t('main.orphanTitle')"
      @close="showOrphanModal = false"
    >
      <div class="space-y-3">
        <p class="text-[13.5px] text-[var(--text-secondary)]">
          {{ t("main.orphanDesc") }}
        </p>
        <div
          v-for="item in appStore.tempOrphans"
          :key="item.id"
          class="elevated-card p-3 flex items-center justify-between gap-3"
        >
          <div>
            <div class="text-[14px] font-medium">
              {{ item.kind === "recording" ? t("main.orphanRecording") : t("main.orphanAudio") }}
            </div>
            <div class="text-[12px] text-[var(--text-muted)] mt-0.5">
              {{ formatBytes(item.byteSize) }} · {{ formatDuration(item.durationMs) }}
            </div>
          </div>
          <div class="flex gap-2">
            <AppButton size="xs" variant="primary" @click="recoverOrphan(item)">
              {{ t("main.recoverSave") }}
            </AppButton>
            <AppButton size="xs" variant="danger" @click="discardOrphan(item)">
              {{ t("common.delete") }}
            </AppButton>
          </div>
        </div>
      </div>
    </AppModal>
  </div>
</template>
