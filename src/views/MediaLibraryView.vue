<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { api, fallbackToOriginalImage, safeListen, toMediaUrl } from "@/api/tauri";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import { formatBytes, formatDuration, formatRelativeTime } from "@/utils/format";
import type { ImageEditRequest, MediaFolder, MediaRecord, RecordingDraft } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppModal from "@/components/ui/AppModal.vue";
import type { PreviewMediaPayload } from "@/components/ui/MediaLightbox.vue";

const emit = defineEmits<{
  preview: [media: PreviewMediaPayload];
  editImage: [req: ImageEditRequest];
  ocr: [relPath: string];
}>();

const toast = useToastStore();
const { t } = useI18n();

const allRecords = ref<MediaRecord[]>([]);
const folders = ref<MediaFolder[]>([]);
const kindFilter = ref<"all" | "screenshot" | "recording" | "audio">("all");
const selectedFolderId = ref<string>("all"); // "all" | "uncategorized" | folder.id
const searchQuery = ref("");
const transcribingId = ref<string | null>(null);

// Batch multi-select state
const multiSelectMode = ref(false);
const checkedIds = ref<Set<string>>(new Set());

// Menus & popovers
const ctxMenu = ref<{ x: number; y: number; item: MediaRecord } | null>(null);
const ctxMenuRef = ref<HTMLElement | null>(null);
const folderMenu = ref<{ x: number; y: number; folder: MediaFolder } | null>(null);
const folderMenuRef = ref<HTMLElement | null>(null);
const moveMenu = ref<{ x: number; y: number; targetIds: string[]; currentFolderId?: string | null } | null>(null);
const moveMenuRef = ref<HTMLElement | null>(null);

// Inline media record rename state
const editingTitleId = ref<string | null>(null);
const editingTitleInput = ref("");
let editingTitleInputEl: HTMLInputElement | null = null;
let renameSubmitting = false;

function setEditingTitleInputRef(id: string, el: unknown) {
  if (editingTitleId.value === id && el instanceof HTMLInputElement) {
    editingTitleInputEl = el;
  } else if (editingTitleId.value === id && !el) {
    editingTitleInputEl = null;
  }
}

function startRenameRecord(item: MediaRecord) {
  closeAllMenus();
  editingTitleId.value = item.id;
  editingTitleInput.value = item.title;
  void nextTick(() => {
    editingTitleInputEl?.focus();
    editingTitleInputEl?.select();
  });
}

function cancelRenameRecord() {
  editingTitleId.value = null;
  editingTitleInput.value = "";
  editingTitleInputEl = null;
}

async function commitRenameRecord(item: MediaRecord) {
  if (editingTitleId.value !== item.id || renameSubmitting) return;
  const nextTitle = editingTitleInput.value.trim();
  const prevTitle = item.title;
  editingTitleId.value = null;
  editingTitleInput.value = "";
  editingTitleInputEl = null;
  if (!nextTitle || nextTitle === prevTitle) return;
  renameSubmitting = true;
  try {
    const updated = await api.renameMediaRecord(item.id, nextTitle);
    const idx = allRecords.value.findIndex((r) => r.id === updated.id);
    if (idx !== -1) allRecords.value[idx] = updated;
  } catch (err) {
    toast.error(String(err));
  } finally {
    renameSubmitting = false;
  }
}

// Create / rename / delete folder modals
const folderModalOpen = ref(false);
const folderModalMode = ref<"create" | "rename">("create");
const folderModalTargetId = ref<string | null>(null);
const pendingMoveAfterCreateIds = ref<string[]>([]);
const folderNameInput = ref("");
const folderNameError = ref("");
const folderNameInputRef = ref<HTMLInputElement | null>(null);
const deleteFolderTarget = ref<MediaFolder | null>(null);
const batchDeleteConfirmOpen = ref(false);

// Pointer-based drag & drop (works reliably inside Tauri WebView2 / WKWebView where HTML5 DnD is intercepted)
interface ActivePointerDrag {
  kind: "media" | "folder";
  ids: string[];
  folderId: string | null;
  label: string;
  isPinned: boolean;
  startX: number;
  startY: number;
  clientX: number;
  clientY: number;
  active: boolean;
}

const DRAG_THRESHOLD_PX = 6;
const pointerDrag = ref<ActivePointerDrag | null>(null);
const dropHoverFolderKey = ref<string | null>(null);
let suppressNextClick = false;
let suppressClickTimer: number | null = null;

const kindTabs = computed(() => [
  { k: "all", l: t("media.tabAll") },
  { k: "screenshot", l: t("media.tabScreenshot") },
  { k: "recording", l: t("media.tabRecording") },
  { k: "audio", l: t("media.tabAudio") },
]);

const folderMap = computed(() => {
  const m = new Map<string, MediaFolder>();
  for (const f of folders.value) m.set(f.id, f);
  return m;
});

const folderCounts = computed(() => {
  const byFolder = new Map<string, number>();
  let uncategorized = 0;
  for (const r of allRecords.value) {
    if (r.folderId && folderMap.value.has(r.folderId)) {
      byFolder.set(r.folderId, (byFolder.get(r.folderId) ?? 0) + 1);
    } else {
      uncategorized++;
    }
  }
  return {
    total: allRecords.value.length,
    uncategorized,
    byFolder,
  };
});

function matchesKindAndSearch(rec: MediaRecord, kind: typeof kindFilter.value, qLower: string): boolean {
  if (kind !== "all" && rec.kind !== kind) return false;
  if (!qLower) return true;
  return (
    rec.title.toLowerCase().includes(qLower) ||
    rec.transcriptText.toLowerCase().includes(qLower)
  );
}

const filteredRecords = computed(() => {
  const qLower = searchQuery.value.trim().toLowerCase();
  const sel = selectedFolderId.value;
  return allRecords.value.filter((rec) => {
    if (!matchesKindAndSearch(rec, kindFilter.value, qLower)) return false;
    if (sel === "all") return true;
    const validFid = rec.folderId && folderMap.value.has(rec.folderId) ? rec.folderId : null;
    if (sel === "uncategorized") return validFid === null;
    return validFid === sel;
  });
});

const hasSearchMatchesInAllFolders = computed(() => {
  const qLower = searchQuery.value.trim().toLowerCase();
  if (!qLower || selectedFolderId.value === "all" || filteredRecords.value.length > 0) {
    return false;
  }
  return allRecords.value.some((rec) => matchesKindAndSearch(rec, kindFilter.value, qLower));
});

const isCustomFolderSelected = computed(
  () =>
    selectedFolderId.value !== "all" &&
    selectedFolderId.value !== "uncategorized" &&
    folderMap.value.has(selectedFolderId.value)
);

const checkedCount = computed(() => checkedIds.value.size);
const isAllVisibleChecked = computed(
  () =>
    filteredRecords.value.length > 0 &&
    filteredRecords.value.every((r) => checkedIds.value.has(r.id))
);

function folderNameOf(rec: MediaRecord): string | null {
  if (!rec.folderId) return null;
  return folderMap.value.get(rec.folderId)?.name ?? null;
}

function getCountForFolder(folderId: string): number {
  return folderCounts.value.byFolder.get(folderId) ?? 0;
}

async function refresh() {
  try {
    const [recs, flds] = await Promise.all([
      api.listMediaRecords("all", ""),
      api.listMediaFolders(),
    ]);
    allRecords.value = recs;
    folders.value = flds;
    if (
      selectedFolderId.value !== "all" &&
      selectedFolderId.value !== "uncategorized" &&
      !flds.some((f) => f.id === selectedFolderId.value)
    ) {
      selectedFolderId.value = "all";
    }
    const aliveIds = new Set(recs.map((r) => r.id));
    if (checkedIds.value.size > 0) {
      const next = new Set<string>();
      for (const id of checkedIds.value) {
        if (aliveIds.has(id)) next.add(id);
      }
      checkedIds.value = next;
    }
  } catch {
    allRecords.value = [];
  }
}

watch(selectedFolderId, () => {
  if (multiSelectMode.value) {
    checkedIds.value = new Set();
  }
});

let unlistenMedia: (() => void) | null = null;

function onWindowFocus() {
  void refresh();
}

function clampPopoverPos(
  clickX: number,
  clickY: number,
  estW: number,
  estH: number
): { x: number; y: number } {
  const pad = 10;
  return {
    x:
      clickX + estW > window.innerWidth - pad
        ? Math.max(pad, window.innerWidth - estW - pad)
        : Math.max(pad, clickX),
    y:
      clickY + estH > window.innerHeight - pad
        ? Math.max(pad, clickY - estH)
        : Math.max(pad, clickY),
  };
}

function refinePopoverPos(
  el: HTMLElement | null,
  clickX: number,
  clickY: number,
  apply: (x: number, y: number) => void
) {
  if (!el) return;
  const pad = 10;
  const rect = el.getBoundingClientRect();
  let x = clickX;
  let y = clickY;
  if (x + rect.width > window.innerWidth - pad) {
    x = Math.max(pad, window.innerWidth - rect.width - pad);
  }
  if (y + rect.height > window.innerHeight - pad) {
    y = Math.max(pad, clickY - rect.height);
    if (y + rect.height > window.innerHeight - pad) {
      y = Math.max(pad, window.innerHeight - rect.height - pad);
    }
  }
  apply(x, y);
}

function closeAllMenus() {
  ctxMenu.value = null;
  folderMenu.value = null;
  moveMenu.value = null;
}

function openContextMenu(ev: MouseEvent, item: MediaRecord) {
  ev.preventDefault();
  closeAllMenus();
  const { x, y } = clampPopoverPos(ev.clientX, ev.clientY, 176, 250);
  ctxMenu.value = { x, y, item };
  void nextTick(() => {
    refinePopoverPos(ctxMenuRef.value, ev.clientX, ev.clientY, (nx, ny) => {
      if (ctxMenu.value) ctxMenu.value = { ...ctxMenu.value, x: nx, y: ny };
    });
  });
}

function openFolderMenu(ev: MouseEvent, folder: MediaFolder) {
  ev.preventDefault();
  ev.stopPropagation();
  closeAllMenus();
  const { x, y } = clampPopoverPos(ev.clientX, ev.clientY, 168, 200);
  folderMenu.value = { x, y, folder };
  void nextTick(() => {
    refinePopoverPos(folderMenuRef.value, ev.clientX, ev.clientY, (nx, ny) => {
      if (folderMenu.value) folderMenu.value = { ...folderMenu.value, x: nx, y: ny };
    });
  });
}

function openMoveMenu(
  anchorX: number,
  anchorY: number,
  targetIds: string[],
  currentFolderId?: string | null
) {
  if (targetIds.length === 0) return;
  closeAllMenus();
  const { x, y } = clampPopoverPos(anchorX, anchorY, 196, 260);
  moveMenu.value = { x, y, targetIds, currentFolderId };
  void nextTick(() => {
    refinePopoverPos(moveMenuRef.value, anchorX, anchorY, (nx, ny) => {
      if (moveMenu.value) moveMenu.value = { ...moveMenu.value, x: nx, y: ny };
    });
  });
}

function openMoveMenuFromButton(ev: MouseEvent, item: MediaRecord) {
  ev.stopPropagation();
  const rect = (ev.currentTarget as HTMLElement).getBoundingClientRect();
  openMoveMenu(rect.left, rect.bottom + 4, [item.id], item.folderId ?? null);
}

function openBatchMoveMenu(ev: MouseEvent) {
  const rect = (ev.currentTarget as HTMLElement).getBoundingClientRect();
  openMoveMenu(rect.left, rect.bottom + 4, Array.from(checkedIds.value), undefined);
}

function runCtxAction(action: (item: MediaRecord) => void) {
  const target = ctxMenu.value?.item;
  const x = ctxMenu.value?.x ?? 20;
  const y = ctxMenu.value?.y ?? 20;
  closeAllMenus();
  if (!target) return;
  if (action === triggerMoveFromCtx) {
    openMoveMenu(x, y, [target.id], target.folderId ?? null);
    return;
  }
  action(target);
}

function triggerMoveFromCtx(_item: MediaRecord) {
  // Marker handled inside runCtxAction so menu position is preserved
}

function onWindowKeyDown(ev: KeyboardEvent) {
  if (ev.key !== "Escape") return;
  if (ctxMenu.value || folderMenu.value || moveMenu.value) {
    ev.preventDefault();
    ev.stopPropagation();
    closeAllMenus();
  }
}

onMounted(async () => {
  window.addEventListener("pointerdown", closeAllMenus);
  window.addEventListener("keydown", onWindowKeyDown, true);
  window.addEventListener("resize", closeAllMenus);
  await refresh();
  window.addEventListener("focus", onWindowFocus);
  unlistenMedia = await safeListen("media-updated", () => {
    void refresh();
  });
});

onBeforeUnmount(() => {
  cleanupPointerDrag();
  if (suppressClickTimer !== null) window.clearTimeout(suppressClickTimer);
  window.removeEventListener("pointerdown", closeAllMenus);
  window.removeEventListener("keydown", onWindowKeyDown, true);
  window.removeEventListener("resize", closeAllMenus);
  window.removeEventListener("focus", onWindowFocus);
  unlistenMedia?.();
});

// ==================== Folder CRUD / Pin / Reorder ====================

function openCreateFolderModal(moveTargetIds: string[] = []) {
  closeAllMenus();
  folderModalMode.value = "create";
  folderModalTargetId.value = null;
  pendingMoveAfterCreateIds.value = moveTargetIds.slice();
  folderNameInput.value = "";
  folderNameError.value = "";
  folderModalOpen.value = true;
  void nextTick(() => folderNameInputRef.value?.focus());
}

function openRenameFolderModal(folder: MediaFolder) {
  closeAllMenus();
  folderModalMode.value = "rename";
  folderModalTargetId.value = folder.id;
  pendingMoveAfterCreateIds.value = [];
  folderNameInput.value = folder.name;
  folderNameError.value = "";
  folderModalOpen.value = true;
  void nextTick(() => {
    folderNameInputRef.value?.focus();
    folderNameInputRef.value?.select();
  });
}

function closeFolderModal() {
  folderModalOpen.value = false;
  pendingMoveAfterCreateIds.value = [];
  folderNameError.value = "";
}

async function submitFolderModal() {
  const name = folderNameInput.value.trim();
  if (!name) {
    folderNameError.value = String(t("media.folderNameRequired"));
    void nextTick(() => folderNameInputRef.value?.focus());
    return;
  }
  folderNameError.value = "";
  try {
    if (folderModalMode.value === "create") {
      const moveIds = pendingMoveAfterCreateIds.value.slice();
      const created = await api.createMediaFolder(name);
      pendingMoveAfterCreateIds.value = [];
      folderModalOpen.value = false;
      if (moveIds.length > 0) {
        const updated = await api.moveMediaRecordsToFolder(moveIds, created.id);
        if (multiSelectMode.value) {
          checkedIds.value = new Set();
        }
        toast.success(t("media.movedToFolder", { n: updated, name: created.name }));
        await refresh();
      } else {
        toast.success(t("media.folderCreated", { name: created.name }));
        await refresh();
        selectedFolderId.value = created.id;
      }
    } else if (folderModalTargetId.value) {
      const renamed = await api.renameMediaFolder(folderModalTargetId.value, name);
      folderModalOpen.value = false;
      toast.success(t("media.folderRenamed", { name: renamed.name }));
      await refresh();
    }
  } catch (err) {
    folderNameError.value = String(err);
  }
}

async function handleTogglePinFolder(folder: MediaFolder) {
  closeAllMenus();
  try {
    await api.togglePinMediaFolder(folder.id);
    await refresh();
  } catch (err) {
    toast.error(String(err));
  }
}

function canShiftFolder(folder: MediaFolder, dir: -1 | 1): boolean {
  const group = folders.value.filter((f) => f.isPinned === folder.isPinned);
  const idx = group.findIndex((f) => f.id === folder.id);
  const nextIdx = idx + dir;
  return idx >= 0 && nextIdx >= 0 && nextIdx < group.length;
}

async function reorderFolderInGroup(folderId: string, toIndex: number) {
  const src = folderMap.value.get(folderId);
  if (!src) return;
  const sameGroup = folders.value.filter((f) => f.isPinned === src.isPinned);
  const fromIdx = sameGroup.findIndex((f) => f.id === folderId);
  if (fromIdx < 0 || toIndex < 0 || toIndex >= sameGroup.length || fromIdx === toIndex) return;
  const nextGroup = sameGroup.slice();
  const [moved] = nextGroup.splice(fromIdx, 1);
  nextGroup.splice(toIndex, 0, moved);
  const otherGroup = folders.value.filter((f) => f.isPinned !== src.isPinned);
  const orderedIds = src.isPinned
    ? [...nextGroup, ...otherGroup].map((f) => f.id)
    : [...otherGroup, ...nextGroup].map((f) => f.id);
  try {
    folders.value = await api.reorderMediaFolders(orderedIds);
  } catch (err) {
    toast.error(String(err));
  }
}

async function shiftFolder(folder: MediaFolder, dir: -1 | 1) {
  closeAllMenus();
  const group = folders.value.filter((f) => f.isPinned === folder.isPinned);
  const idx = group.findIndex((f) => f.id === folder.id);
  await reorderFolderInGroup(folder.id, idx + dir);
}

function promptDeleteFolder(folder: MediaFolder) {
  closeAllMenus();
  deleteFolderTarget.value = folder;
}

async function confirmDeleteFolder() {
  const target = deleteFolderTarget.value;
  if (!target) return;
  deleteFolderTarget.value = null;
  try {
    const moved = await api.deleteMediaFolder(target.id);
    if (selectedFolderId.value === target.id) {
      selectedFolderId.value = "all";
    }
    toast.info(t("media.folderDeleted", { n: moved }));
    await refresh();
  } catch (err) {
    toast.error(String(err));
  }
}

// ==================== Move & Batch Multi-Select ====================

function toggleMultiSelectMode() {
  multiSelectMode.value = !multiSelectMode.value;
  checkedIds.value = new Set();
  closeAllMenus();
}

function toggleCheckItem(id: string) {
  const next = new Set(checkedIds.value);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  checkedIds.value = next;
}

function toggleSelectAllVisible() {
  if (isAllVisibleChecked.value) {
    checkedIds.value = new Set();
  } else {
    checkedIds.value = new Set(filteredRecords.value.map((r) => r.id));
  }
}

function handleBatchDelete() {
  if (checkedIds.value.size === 0) return;
  closeAllMenus();
  batchDeleteConfirmOpen.value = true;
}

async function confirmBatchDelete() {
  batchDeleteConfirmOpen.value = false;
  const ids = Array.from(checkedIds.value);
  if (ids.length === 0) return;
  const succeeded = new Set<string>();
  let failed = 0;
  for (const id of ids) {
    try {
      await api.deleteMediaRecord(id);
      succeeded.add(id);
    } catch {
      failed++;
    }
  }
  if (succeeded.size > 0) {
    toast.info(t("media.batchDeleted", { n: succeeded.size }));
    const nextChecked = new Set(checkedIds.value);
    for (const id of succeeded) nextChecked.delete(id);
    checkedIds.value = nextChecked;
    await refresh();
  }
  if (failed > 0) {
    toast.error(t("media.deleteFailed", { err: `${failed}` }));
  }
}

async function moveItemsToFolder(ids: string[], folderId: string | null) {
  closeAllMenus();
  if (ids.length === 0) return;
  const targetIds = ids.filter((id) => {
    const rec = allRecords.value.find((r) => r.id === id);
    if (!rec) return false;
    const currentValidFid = rec.folderId && folderMap.value.has(rec.folderId) ? rec.folderId : null;
    return currentValidFid !== folderId;
  });
  if (targetIds.length === 0) return;
  try {
    const updated = await api.moveMediaRecordsToFolder(targetIds, folderId);
    const label = folderId
      ? folderMap.value.get(folderId)?.name ?? ""
      : t("media.folderUncategorized");
    toast.success(t("media.movedToFolder", { n: updated, name: label }));
    if (multiSelectMode.value) {
      checkedIds.value = new Set();
    }
    await refresh();
  } catch (err) {
    toast.error(String(err));
  }
}

// ==================== Pointer Drag & Drop (WebView2/WKWebView safe) ====================

function scheduleClearSuppressClick() {
  if (suppressClickTimer !== null) window.clearTimeout(suppressClickTimer);
  suppressClickTimer = window.setTimeout(() => {
    suppressNextClick = false;
    suppressClickTimer = null;
  }, 80);
}

function selectFolderTab(key: string) {
  if (suppressNextClick) return;
  selectedFolderId.value = key;
}

function cleanupPointerDrag() {
  pointerDrag.value = null;
  dropHoverFolderKey.value = null;
  document.documentElement.classList.remove("nav-dragging");
  window.removeEventListener("pointermove", onGlobalPointerMove);
  window.removeEventListener("pointerup", onGlobalPointerUp);
  window.removeEventListener("pointercancel", onGlobalPointerCancel);
  window.removeEventListener("blur", onGlobalPointerCancel);
  window.removeEventListener("keydown", onDragEscapeKey, true);
}

function attachPointerDragListeners() {
  window.addEventListener("pointermove", onGlobalPointerMove);
  window.addEventListener("pointerup", onGlobalPointerUp);
  window.addEventListener("pointercancel", onGlobalPointerCancel);
  window.addEventListener("blur", onGlobalPointerCancel);
  window.addEventListener("keydown", onDragEscapeKey, true);
}

function onCardPointerDown(ev: PointerEvent, item: MediaRecord) {
  if (ev.button !== 0) return;
  const targetEl = ev.target as HTMLElement | null;
  if (targetEl?.closest("button, input, textarea, select, a, .selectable")) return;
  const ids =
    multiSelectMode.value && checkedIds.value.has(item.id)
      ? Array.from(checkedIds.value)
      : [item.id];
  const label =
    ids.length > 1
      ? t("media.selectedCount", { n: ids.length })
      : item.title || item.relPath;
  pointerDrag.value = {
    kind: "media",
    ids,
    folderId: null,
    label,
    isPinned: false,
    startX: ev.clientX,
    startY: ev.clientY,
    clientX: ev.clientX,
    clientY: ev.clientY,
    active: false,
  };
  attachPointerDragListeners();
}

function onFolderPointerDown(ev: PointerEvent, folder: MediaFolder) {
  if (ev.button !== 0) return;
  pointerDrag.value = {
    kind: "folder",
    ids: [],
    folderId: folder.id,
    label: folder.name,
    isPinned: folder.isPinned,
    startX: ev.clientX,
    startY: ev.clientY,
    clientX: ev.clientX,
    clientY: ev.clientY,
    active: false,
  };
  attachPointerDragListeners();
}

function resolveDropTargetKey(clientX: number, clientY: number, drag: ActivePointerDrag): string | null {
  const el = document.elementFromPoint(clientX, clientY) as HTMLElement | null;
  const pill = el?.closest("[data-folder-drop-key]") as HTMLElement | null;
  const key = pill?.dataset.folderDropKey ?? null;
  if (!key) return null;

  if (drag.kind === "media") {
    return key;
  }
  if (drag.kind === "folder" && drag.folderId && key !== "uncategorized" && key !== drag.folderId) {
    const dst = folderMap.value.get(key);
    if (dst && dst.isPinned === drag.isPinned) {
      return key;
    }
  }
  return null;
}

function onGlobalPointerMove(ev: PointerEvent) {
  const drag = pointerDrag.value;
  if (!drag) return;
  if (!drag.active) {
    const dist = Math.hypot(ev.clientX - drag.startX, ev.clientY - drag.startY);
    if (dist < DRAG_THRESHOLD_PX) return;
    drag.active = true;
    suppressNextClick = true;
    closeAllMenus();
    document.documentElement.classList.add("nav-dragging");
  }
  drag.clientX = ev.clientX;
  drag.clientY = ev.clientY;
  dropHoverFolderKey.value = resolveDropTargetKey(ev.clientX, ev.clientY, drag);
}

function onDragEscapeKey(ev: KeyboardEvent) {
  if (ev.key !== "Escape" || !pointerDrag.value) return;
  ev.preventDefault();
  ev.stopPropagation();
  const wasActive = pointerDrag.value.active;
  cleanupPointerDrag();
  if (wasActive) scheduleClearSuppressClick();
}

function onGlobalPointerCancel() {
  const wasActive = pointerDrag.value?.active ?? false;
  cleanupPointerDrag();
  if (wasActive) scheduleClearSuppressClick();
}

async function onGlobalPointerUp(ev: PointerEvent) {
  const drag = pointerDrag.value;
  if (!drag) return;
  if (!drag.active) {
    cleanupPointerDrag();
    return;
  }
  const targetKey = resolveDropTargetKey(ev.clientX, ev.clientY, drag);
  cleanupPointerDrag();
  scheduleClearSuppressClick();

  if (!targetKey) return;
  if (drag.kind === "media") {
    const targetFolderId = targetKey === "uncategorized" ? null : targetKey;
    await moveItemsToFolder(drag.ids, targetFolderId);
    return;
  }
  if (drag.kind === "folder" && drag.folderId && targetKey !== "uncategorized" && targetKey !== drag.folderId) {
    const src = folderMap.value.get(drag.folderId);
    const dst = folderMap.value.get(targetKey);
    if (!src || !dst || src.isPinned !== dst.isPinned) return;
    const sameGroup = folders.value.filter((f) => f.isPinned === src.isPinned);
    const toIdx = sameGroup.findIndex((f) => f.id === targetKey);
    await reorderFolderInGroup(drag.folderId, toIdx);
  }
}

const isDraggingMedia = computed(() => pointerDrag.value?.active && pointerDrag.value.kind === "media");
const activeDragMediaIds = computed(() =>
  pointerDrag.value?.active && pointerDrag.value.kind === "media" ? pointerDrag.value.ids : []
);
const activeDragFolderId = computed(() =>
  pointerDrag.value?.active && pointerDrag.value.kind === "folder" ? pointerDrag.value.folderId : null
);

// ==================== Media Actions ====================

function handleCardClick(item: MediaRecord, ev: MouseEvent) {
  if (suppressNextClick) return;
  if (multiSelectMode.value) {
    toggleCheckItem(item.id);
    return;
  }
  if (ev.ctrlKey || ev.metaKey) {
    multiSelectMode.value = true;
    checkedIds.value = new Set([item.id]);
    return;
  }
  openPreview(item);
}

function buildEditorDraft(item: MediaRecord): RecordingDraft {
  return {
    sessionId: `lib-${item.id.slice(0, 8)}-${Date.now()}`,
    mode: item.kind === "recording" ? "screen" : "audio",
    tempRelPath: item.relPath,
    byteSize: item.byteSize,
    durationMs: item.durationMs,
    width: item.width,
    height: item.height,
    fps: item.fps || 60,
    hasAudio: true,
    targetFolderId: item.folderId ?? null,
    title: item.title || undefined,
  };
}

function openPreview(item: MediaRecord) {
  const kind =
    item.kind === "screenshot"
      ? "image"
      : item.kind === "recording"
      ? "video"
      : "audio";
  emit("preview", {
    kind,
    relPath: item.relPath,
    title: item.title || item.relPath,
    mediaId: item.id,
    editSource: item.kind === "screenshot" ? { kind: "media", id: item.id } : undefined,
    videoDraft: item.kind === "recording" ? buildEditorDraft(item) : undefined,
    inMediaLibrary: true,
  });
}

async function handleReveal(item: MediaRecord) {
  try {
    await api.openFolderInExplorer(item.relPath);
  } catch (err) {
    toast.error(t("main.revealFailed", { err: String(err) }));
  }
}

function handleEditImage(item: MediaRecord) {
  if (item.kind !== "screenshot") return;
  emit("editImage", {
    relPath: item.relPath,
    title: item.title || item.relPath,
    source: { kind: "media", id: item.id },
  });
}

function handleOcr(item: MediaRecord) {
  emit("ocr", item.relPath);
}

async function handlePin(item: MediaRecord) {
  try {
    await api.openPinFromFile(item.relPath, item.width, item.height);
  } catch (err) {
    toast.error(t("main.pinFailed", { err: String(err) }));
  }
}

async function handleTranscribe(item: MediaRecord) {
  transcribingId.value = item.id;
  try {
    const updated = await api.transcribeMediaRecord(item.id);
    const idx = allRecords.value.findIndex((r) => r.id === updated.id);
    if (idx !== -1) allRecords.value[idx] = updated;
    toast.success(t("media.transcribeDone"));
  } catch (err) {
    toast.error(`${err}`);
  } finally {
    transcribingId.value = null;
  }
}

async function handleTranscriptToNote(item: MediaRecord) {
  try {
    await api.transcriptToNote(item.id);
    toast.success(t("media.savedTranscript"));
  } catch (err) {
    toast.error(t("media.toNoteFailed", { err: String(err) }));
  }
}

async function handleDelete(item: MediaRecord) {
  try {
    await api.deleteMediaRecord(item.id);
    allRecords.value = allRecords.value.filter((r) => r.id !== item.id);
    if (checkedIds.value.has(item.id)) {
      const next = new Set(checkedIds.value);
      next.delete(item.id);
      checkedIds.value = next;
    }
    toast.info(t("media.deleted"));
  } catch (err) {
    toast.error(t("media.deleteFailed", { err: String(err) }));
  }
}

async function handleImportLocalMedia() {
  try {
    const picked = await openFileDialog({
      multiple: false,
      filters: [
        {
          name: t("media.importLocal"),
          extensions: [
            "mp4", "mov", "mkv", "webm", "avi", "m4v",
            "mp3", "m4a", "wav", "ogg", "flac", "aac",
          ],
        },
      ],
    });
    if (!picked || Array.isArray(picked)) return;
    const targetFolderId = isCustomFolderSelected.value ? selectedFolderId.value : null;
    await api.importLocalMediaForEditor(picked, targetFolderId);
  } catch (err) {
    toast.error(t("media.importFailed", { err: String(err) }));
  }
}

async function handleOpenInEditor(item: MediaRecord) {
  try {
    await api.openMediaEditor(buildEditorDraft(item));
  } catch (err) {
    toast.error(t("media.importFailed", { err: String(err) }));
  }
}
</script>

<template>
  <div class="h-full flex flex-col gap-3 min-h-0">
    <!-- Title row -->
    <div class="flex items-center justify-between gap-2">
      <div class="flex items-baseline gap-2.5">
        <h1 class="text-[20px] font-bold tracking-tight text-[var(--text-primary)]">
          {{ t("media.title") }}
        </h1>
        <span class="text-[12.5px] font-mono text-[var(--text-muted)]">
          {{ t("media.itemsCount", { n: filteredRecords.length }) }}
        </span>
      </div>
      <div class="flex items-center gap-2">
        <AppButton
          v-if="allRecords.length > 0"
          size="xs"
          :active="multiSelectMode"
          @click="toggleMultiSelectMode"
        >
          <AppIcon name="check-square" :size="13" />
          {{ multiSelectMode ? t("media.batchDone") : t("media.batchManage") }}
        </AppButton>
        <AppButton size="xs" variant="primary" @click="handleImportLocalMedia">
          <AppIcon name="upload" :size="13" /> {{ t("media.importLocal") }}
        </AppButton>
      </div>
    </div>

    <!-- Search + Type Tabs -->
    <div class="flex flex-wrap items-center gap-2.5">
      <div
        class="flex-1 min-w-[200px] flex items-center gap-2 px-3 h-9 rounded-[10px] bg-[var(--bg-surface)] border border-[var(--border-subtle)] focus-within:border-[var(--accent)] transition-colors"
      >
        <AppIcon name="search" :size="15" class="text-[var(--text-muted)]" />
        <input
          v-model="searchQuery"
          type="text"
          :placeholder="t('media.searchPlaceholder')"
          :aria-label="t('media.searchPlaceholder')"
          class="flex-1 bg-transparent outline-none text-[13.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)]"
        />
      </div>

      <div class="flex rounded-[10px] bg-[var(--bg-surface)] border border-[var(--border-subtle)] p-1 gap-0.5">
        <button
          v-for="tab in kindTabs"
          :key="tab.k"
          type="button"
          class="px-3 py-1 text-[12.5px] font-medium rounded-[7px] cursor-pointer transition-colors"
          :class="
            kindFilter === tab.k
              ? 'bg-[var(--accent)] text-white'
              : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
          "
          @click="kindFilter = tab.k as typeof kindFilter"
        >
          {{ tab.l }}
        </button>
      </div>
    </div>

    <!-- Lightweight Horizontal Folder Strip (single-level virtual folders + drag-drop target & reorder) -->
    <div class="flex items-center gap-1.5 overflow-x-auto pb-0.5 shrink-0">
      <button
        type="button"
        class="shrink-0 inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-[12.5px] font-medium border cursor-pointer select-none transition-colors"
        :class="
          selectedFolderId === 'all'
            ? 'bg-[var(--accent-soft)] text-[var(--accent)] border-[var(--accent)]/40'
            : 'bg-[var(--bg-surface)] text-[var(--text-secondary)] border-[var(--border-subtle)] hover:text-[var(--text-primary)]'
        "
        @click="selectFolderTab('all')"
      >
        <span>{{ t("media.folderAll") }}</span>
        <span class="font-mono text-[11px] opacity-75">{{ folderCounts.total }}</span>
      </button>

      <button
        type="button"
        data-folder-drop-key="uncategorized"
        class="shrink-0 inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-[12.5px] font-medium border cursor-pointer select-none transition-colors"
        :class="[
          selectedFolderId === 'uncategorized'
            ? 'bg-[var(--accent-soft)] text-[var(--accent)] border-[var(--accent)]/40'
            : 'bg-[var(--bg-surface)] text-[var(--text-secondary)] border-[var(--border-subtle)] hover:text-[var(--text-primary)]',
          dropHoverFolderKey === 'uncategorized'
            ? '!border-[var(--accent)] !bg-[var(--accent-soft)] !text-[var(--accent)] ring-1 ring-[var(--accent)]'
            : '',
        ]"
        :title="isDraggingMedia ? t('media.dropHint') : undefined"
        @click="selectFolderTab('uncategorized')"
      >
        <span>{{ t("media.folderUncategorized") }}</span>
        <span class="font-mono text-[11px] opacity-75">{{ folderCounts.uncategorized }}</span>
      </button>

      <button
        v-for="folder in folders"
        :key="folder.id"
        type="button"
        :data-folder-drop-key="folder.id"
        class="shrink-0 inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-[12.5px] font-medium border cursor-pointer select-none transition-colors"
        :class="[
          selectedFolderId === folder.id
            ? 'bg-[var(--accent-soft)] text-[var(--accent)] border-[var(--accent)]/40'
            : 'bg-[var(--bg-surface)] text-[var(--text-secondary)] border-[var(--border-subtle)] hover:text-[var(--text-primary)]',
          dropHoverFolderKey === folder.id
            ? '!border-[var(--accent)] !bg-[var(--accent-soft)] !text-[var(--accent)] ring-1 ring-[var(--accent)]'
            : '',
          activeDragFolderId === folder.id ? 'opacity-50' : '',
        ]"
        :title="isDraggingMedia ? t('media.dropHint') : folder.name"
        @click="selectFolderTab(folder.id)"
        @contextmenu="openFolderMenu($event, folder)"
        @pointerdown="onFolderPointerDown($event, folder)"
      >
        <AppIcon v-if="folder.isPinned" name="arrow-to-top" :size="11" :filled="true" class="opacity-85" />
        <AppIcon v-else name="folder" :size="12" class="opacity-75" />
        <span class="max-w-[140px] truncate">{{ folder.name }}</span>
        <span class="font-mono text-[11px] opacity-75">{{ getCountForFolder(folder.id) }}</span>
      </button>

      <button
        type="button"
        class="shrink-0 inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-[12.5px] font-medium border border-dashed border-[var(--border-strong)] text-[var(--text-secondary)] hover:text-[var(--accent)] hover:border-[var(--accent)]/60 cursor-pointer transition-colors"
        @click="openCreateFolderModal()"
      >
        <AppIcon name="plus" :size="12" />
        <span>{{ t("media.folderNew") }}</span>
      </button>
    </div>

    <!-- Batch Multi-Select Bar -->
    <div
      v-if="multiSelectMode"
      class="flex flex-wrap items-center justify-between gap-2 px-3 py-2 rounded-xl bg-[var(--accent-soft)] border border-[var(--accent)]/30 text-[12.5px]"
    >
      <div class="flex items-center gap-2.5">
        <button
          type="button"
          class="font-medium text-[var(--accent)] hover:underline cursor-pointer"
          @click="toggleSelectAllVisible"
        >
          {{ isAllVisibleChecked ? t("media.clearSelection") : t("media.selectAll") }}
        </button>
        <span class="text-[var(--text-secondary)]">
          {{ t("media.selectedCount", { n: checkedCount }) }}
        </span>
      </div>
      <div class="flex items-center gap-2">
        <AppButton
          size="xs"
          variant="primary"
          :disabled="checkedCount === 0"
          @click="openBatchMoveMenu"
        >
          <AppIcon name="folder-input" :size="13" /> {{ t("media.moveTo") }}
        </AppButton>
        <AppButton
          size="xs"
          variant="danger"
          :disabled="checkedCount === 0"
          @click="handleBatchDelete"
        >
          <AppIcon name="trash" :size="13" /> {{ t("common.delete") }}
        </AppButton>
      </div>
    </div>

    <!-- Media Cards Grid -->
    <div
      class="flex-1 overflow-y-auto grid grid-cols-[repeat(auto-fill,minmax(258px,1fr))] gap-3.5 content-start pr-1"
      @scroll="closeAllMenus"
    >
      <div
        v-if="filteredRecords.length === 0"
        class="col-span-full h-52 flex flex-col items-center justify-center text-[var(--text-muted)] gap-2.5 text-center px-4"
      >
        <AppIcon :name="isCustomFolderSelected ? 'folder' : 'media'" :size="34" class="opacity-45" />
        <template v-if="hasSearchMatchesInAllFolders">
          <span class="text-[14px]">{{ t("media.searchNoMatchInFolder") }}</span>
          <AppButton size="xs" variant="primary" @click="selectedFolderId = 'all'">
            {{ t("media.searchAllMedia") }}
          </AppButton>
        </template>
        <template v-else-if="isCustomFolderSelected && !searchQuery.trim()">
          <span class="text-[14px]">{{ t("media.emptyFolder") }}</span>
          <span class="text-[12.5px] opacity-80">{{ t("media.emptyFolderHint") }}</span>
        </template>
        <template v-else>
          <span class="text-[14px]">{{ t("media.empty") }}</span>
        </template>
      </div>

      <div
        v-for="item in filteredRecords"
        :key="item.id"
        class="group panel-card p-2 flex flex-col gap-2 hover:border-[var(--border-strong)] transition-colors relative"
        :class="[
          ctxMenu?.item.id === item.id ? '!border-[var(--accent)]/60' : '',
          multiSelectMode && checkedIds.has(item.id) ? '!border-[var(--accent)] ring-1 ring-[var(--accent)]/40' : '',
          activeDragMediaIds.includes(item.id) ? 'opacity-55' : '',
        ]"
        @contextmenu="openContextMenu($event, item)"
        @pointerdown="onCardPointerDown($event, item)"
      >
        <!-- Thumbnail / cover -->
        <div
          class="relative aspect-[16/10] w-full rounded-lg overflow-hidden bg-black/40 flex items-center justify-center cursor-pointer"
          @click="handleCardClick(item, $event)"
        >
          <!-- Multi-select checkbox badge -->
          <span
            v-if="multiSelectMode"
            class="absolute top-2 left-2 z-20 w-5 h-5 rounded-md border flex items-center justify-center transition-colors"
            :class="
              checkedIds.has(item.id)
                ? 'bg-[var(--accent)] border-[var(--accent)] text-white'
                : 'bg-black/55 border-white/70 text-transparent'
            "
          >
            <AppIcon name="check" :size="12" />
          </span>

          <!-- Folder badge (shown in All view only) -->
          <span
            v-if="selectedFolderId === 'all' && folderNameOf(item)"
            class="absolute top-2 z-20 inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-black/70 text-white/95 text-[11px] max-w-[55%] pointer-events-none"
            :class="multiSelectMode ? 'left-9' : 'left-2'"
          >
            <AppIcon name="folder" :size="10" class="shrink-0 opacity-85" />
            <span class="truncate">{{ folderNameOf(item) }}</span>
          </span>

          <!-- Hover top-right quick icon actions (Move / Delete) -->
          <div
            v-if="!multiSelectMode && !pointerDrag?.active"
            class="absolute top-2 right-2 z-20 flex items-center gap-1 opacity-0 group-hover:opacity-100 focus-within:opacity-100 transition-opacity"
          >
            <button
              type="button"
              class="w-6 h-6 rounded-md bg-black/70 hover:bg-black/85 text-white flex items-center justify-center cursor-pointer transition-colors"
              :title="t('media.moveTo')"
              @click.stop="openMoveMenuFromButton($event, item)"
            >
              <AppIcon name="folder-input" :size="12.5" />
            </button>
            <button
              type="button"
              class="w-6 h-6 rounded-md bg-black/70 hover:bg-[var(--danger)] text-white flex items-center justify-center cursor-pointer transition-colors"
              :title="t('common.delete')"
              @click.stop="handleDelete(item)"
            >
              <AppIcon name="trash" :size="12.5" />
            </button>
          </div>

          <img
            v-if="item.kind === 'screenshot'"
            :src="toMediaUrl(item.thumbRelPath || item.relPath)"
            class="w-full h-full object-cover"
            draggable="false"
            @error="fallbackToOriginalImage($event, item.relPath)"
          />
          <template v-else-if="item.kind === 'recording'">
            <img
              v-if="item.thumbRelPath"
              :src="toMediaUrl(item.thumbRelPath)"
              class="absolute inset-0 w-full h-full object-cover opacity-75"
              draggable="false"
              @error="fallbackToOriginalImage($event)"
            />
            <div class="relative z-10 w-10 h-10 rounded-full bg-black/65 text-white flex items-center justify-center">
              <AppIcon name="play" :size="17" />
            </div>
            <span
              class="absolute bottom-2 right-2 px-2 py-0.5 rounded-md bg-black/75 text-white text-[11px] font-mono transition-opacity"
              :class="!multiSelectMode && !pointerDrag?.active ? 'group-hover:opacity-0' : ''"
            >
              {{ formatDuration(item.durationMs) }} · {{ item.fps }}fps
            </span>
          </template>
          <div v-else class="flex flex-col items-center gap-1.5 text-[var(--accent)]">
            <AppIcon name="mic" :size="26" />
            <span class="text-[12px] font-mono text-[var(--text-secondary)]">
              {{ formatDuration(item.durationMs) }}
            </span>
          </div>

          <!-- Hover bottom action bar -->
          <div
            v-if="!multiSelectMode && !pointerDrag?.active"
            class="absolute inset-x-0 bottom-0 z-20 flex items-center justify-center gap-1 pt-6 pb-1.5 px-1.5 bg-gradient-to-t from-black/75 via-black/40 to-transparent opacity-0 group-hover:opacity-100 focus-within:opacity-100 transition-opacity"
          >
            <template v-if="item.kind === 'screenshot'">
              <button
                type="button"
                class="inline-flex items-center gap-1 px-2 py-1 rounded-md bg-black/45 hover:bg-black/65 text-white text-[11.5px] font-medium whitespace-nowrap cursor-pointer transition-colors"
                @click.stop="handleEditImage(item)"
              >
                <AppIcon name="edit" :size="12" /> {{ t("lightbox.edit") }}
              </button>
              <button
                type="button"
                class="inline-flex items-center gap-1 px-2 py-1 rounded-md bg-black/45 hover:bg-black/65 text-white text-[11.5px] font-medium whitespace-nowrap cursor-pointer transition-colors"
                @click.stop="handlePin(item)"
              >
                {{ t("media.pin") }}
              </button>
              <button
                type="button"
                class="inline-flex items-center gap-1 px-2 py-1 rounded-md bg-black/45 hover:bg-black/65 text-white text-[11.5px] font-medium whitespace-nowrap cursor-pointer transition-colors"
                @click.stop="handleOcr(item)"
              >
                {{ t("media.ocr") }}
              </button>
            </template>
            <template v-else>
              <button
                type="button"
                class="inline-flex items-center gap-1 px-2 py-1 rounded-md bg-black/45 hover:bg-black/65 text-white text-[11.5px] font-medium whitespace-nowrap cursor-pointer transition-colors"
                @click.stop="handleOpenInEditor(item)"
              >
                <AppIcon name="scissors" :size="12" /> {{ t("media.editInEditor") }}
              </button>
              <button
                type="button"
                class="inline-flex items-center gap-1 px-2 py-1 rounded-md bg-black/45 hover:bg-black/65 text-white text-[11.5px] font-medium whitespace-nowrap cursor-pointer transition-colors disabled:opacity-50 disabled:cursor-not-allowed"
                :disabled="transcribingId === item.id"
                @click.stop="handleTranscribe(item)"
              >
                <AppIcon name="sparkle" :size="12" />
                {{ transcribingId === item.id ? t("media.transcribing") : t("media.transcribe") }}
              </button>
              <button
                v-if="item.transcriptText"
                type="button"
                class="inline-flex items-center gap-1 px-2 py-1 rounded-md bg-black/45 hover:bg-black/65 text-white text-[11.5px] font-medium whitespace-nowrap cursor-pointer transition-colors"
                @click.stop="handleTranscriptToNote(item)"
              >
                {{ t("media.toNote") }}
              </button>
            </template>
          </div>
        </div>

        <!-- Compact 2-line info section -->
        <div class="px-0.5 space-y-0.5 min-w-0">
          <!-- Line 1: Title + inline rename -->
          <div
            v-if="editingTitleId === item.id"
            class="h-[22px] flex items-center"
            @click.stop
            @dblclick.stop
          >
            <input
              :ref="(el) => setEditingTitleInputRef(item.id, el)"
              v-model="editingTitleInput"
              type="text"
              class="w-full h-[22px] px-1.5 rounded bg-[var(--bg-elevated)] border border-[var(--accent)] outline-none text-[13px] font-semibold text-[var(--text-primary)]"
              @keydown.enter.stop.prevent="commitRenameRecord(item)"
              @keydown.esc.stop.prevent="cancelRenameRecord"
              @blur="commitRenameRecord(item)"
            />
          </div>
          <div
            v-else
            class="group/title relative h-[22px] flex items-center gap-1 min-w-0"
            @dblclick.stop="startRenameRecord(item)"
          >
            <span
              class="text-[13px] font-semibold truncate text-[var(--text-primary)] min-w-0"
              :title="item.title"
            >
              {{ item.title }}
            </span>
            <button
              type="button"
              class="opacity-0 group-hover/title:opacity-100 focus:opacity-100 transition-opacity shrink-0 p-0.5 rounded text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] cursor-pointer"
              :title="t('media.renameTitle')"
              @click.stop="startRenameRecord(item)"
            >
              <AppIcon name="pencil" :size="12" />
            </button>
          </div>

          <!-- Line 2: Size / dimensions + relative time -->
          <div class="flex items-center justify-between gap-2 text-[11.5px] text-[var(--text-muted)] leading-tight">
            <span class="truncate">
              {{ formatBytes(item.byteSize) }}
              <template v-if="item.width > 0"> · {{ item.width }}×{{ item.height }}</template>
            </span>
            <span class="shrink-0">{{ formatRelativeTime(item.createdAt) }}</span>
          </div>
        </div>

        <div
          v-if="item.transcriptText"
          class="px-2 py-1 rounded-lg bg-[var(--bg-elevated)] text-[11.5px] text-[var(--text-secondary)] line-clamp-1 selectable"
        >
          {{ item.transcriptText }}
        </div>
      </div>
    </div>

    <!-- Media Item Context Menu (all media types) -->
    <Teleport to="body">
      <div
        v-if="ctxMenu"
        ref="ctxMenuRef"
        class="fixed z-50 w-max min-w-[156px] max-w-[calc(100vw-20px)] max-h-[85vh] overflow-y-auto py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px] text-[var(--text-primary)]"
        style="box-shadow: var(--shadow-popover)"
        :style="{ left: `${ctxMenu.x}px`, top: `${ctxMenu.y}px` }"
        @pointerdown.stop
        @click.stop
        @contextmenu.prevent
      >
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => openPreview(target))"
        >
          <AppIcon name="media" :size="13" />
          <span>{{ t("common.preview") }}</span>
        </button>
        <template v-if="ctxMenu.item.kind === 'screenshot'">
          <button
            type="button"
            class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
            @click="runCtxAction((target) => handleEditImage(target))"
          >
            <AppIcon name="edit" :size="13" />
            <span>{{ t("lightbox.edit") }}</span>
          </button>
          <button
            type="button"
            class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
            @click="runCtxAction((target) => void handlePin(target))"
          >
            <AppIcon name="pin" :size="13" />
            <span>{{ t("media.pin") }}</span>
          </button>
          <button
            type="button"
            class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
            @click="runCtxAction((target) => handleOcr(target))"
          >
            <AppIcon name="ocr" :size="13" />
            <span>{{ t("media.ocr") }}</span>
          </button>
        </template>
        <template v-else>
          <button
            type="button"
            class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
            @click="runCtxAction((target) => void handleOpenInEditor(target))"
          >
            <AppIcon name="scissors" :size="13" />
            <span>{{ t("media.editInEditor") }}</span>
          </button>
          <button
            type="button"
            class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
            @click="runCtxAction((target) => void handleTranscribe(target))"
          >
            <AppIcon name="sparkle" :size="13" />
            <span>{{ t("media.transcribe") }}</span>
          </button>
          <button
            v-if="ctxMenu.item.transcriptText"
            type="button"
            class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
            @click="runCtxAction((target) => void handleTranscriptToNote(target))"
          >
            <AppIcon name="note" :size="13" />
            <span>{{ t("media.toNote") }}</span>
          </button>
        </template>
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => startRenameRecord(target))"
        >
          <AppIcon name="pencil" :size="13" />
          <span>{{ t("media.renameTitle") }}</span>
        </button>
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => void handleReveal(target))"
        >
          <AppIcon name="folder-open" :size="13" />
          <span>{{ t("lightbox.reveal") }}</span>
        </button>
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction(triggerMoveFromCtx)"
        >
          <AppIcon name="folder-input" :size="13" />
          <span>{{ t("media.moveTo") }}</span>
        </button>
        <div class="my-1 border-t border-[var(--border-subtle)]" />
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap text-[var(--danger)] hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => void handleDelete(target))"
        >
          <AppIcon name="trash" :size="13" />
          <span>{{ t("common.delete") }}</span>
        </button>
      </div>
    </Teleport>

    <!-- Folder Context Menu -->
    <Teleport to="body">
      <div
        v-if="folderMenu"
        ref="folderMenuRef"
        class="fixed z-50 w-max min-w-[152px] py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px] text-[var(--text-primary)]"
        style="box-shadow: var(--shadow-popover)"
        :style="{ left: `${folderMenu.x}px`, top: `${folderMenu.y}px` }"
        @pointerdown.stop
        @click.stop
        @contextmenu.prevent
      >
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="handleTogglePinFolder(folderMenu.folder)"
        >
          <AppIcon name="arrow-to-top" :size="13" :filled="folderMenu.folder.isPinned" />
          <span>{{ folderMenu.folder.isPinned ? t("media.folderUnpin") : t("media.folderPin") }}</span>
        </button>
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="openRenameFolderModal(folderMenu.folder)"
        >
          <AppIcon name="pencil" :size="13" />
          <span>{{ t("media.renameTitle") }}</span>
        </button>
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed"
          :disabled="!canShiftFolder(folderMenu.folder, -1)"
          @click="shiftFolder(folderMenu.folder, -1)"
        >
          <span class="w-[13px] text-center">←</span>
          <span>{{ t("media.folderMoveLeft") }}</span>
        </button>
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed"
          :disabled="!canShiftFolder(folderMenu.folder, 1)"
          @click="shiftFolder(folderMenu.folder, 1)"
        >
          <span class="w-[13px] text-center">→</span>
          <span>{{ t("media.folderMoveRight") }}</span>
        </button>
        <div class="my-1 border-t border-[var(--border-subtle)]" />
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap text-[var(--danger)] hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="promptDeleteFolder(folderMenu.folder)"
        >
          <AppIcon name="trash" :size="13" />
          <span>{{ t("media.folderDelete") }}</span>
        </button>
      </div>
    </Teleport>

    <!-- Move-to-Folder Popover (single or batch) -->
    <Teleport to="body">
      <div
        v-if="moveMenu"
        ref="moveMenuRef"
        class="fixed z-50 w-max min-w-[180px] max-w-[260px] max-h-[60vh] overflow-y-auto py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px] text-[var(--text-primary)]"
        style="box-shadow: var(--shadow-popover)"
        :style="{ left: `${moveMenu.x}px`, top: `${moveMenu.y}px` }"
        @pointerdown.stop
        @click.stop
        @contextmenu.prevent
      >
        <button
          type="button"
          class="flex items-center justify-between gap-2 w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="moveItemsToFolder(moveMenu.targetIds, null)"
        >
          <span class="truncate">{{ t("media.moveToUncategorized") }}</span>
          <AppIcon
            v-if="moveMenu.currentFolderId === null"
            name="check"
            :size="13"
            class="text-[var(--accent)] shrink-0"
          />
        </button>
        <div v-if="folders.length > 0" class="my-1 border-t border-[var(--border-subtle)]" />
        <button
          v-for="folder in folders"
          :key="folder.id"
          type="button"
          class="flex items-center justify-between gap-2 w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="moveItemsToFolder(moveMenu.targetIds, folder.id)"
        >
          <span class="inline-flex items-center gap-1.5 min-w-0">
            <AppIcon
              :name="folder.isPinned ? 'arrow-to-top' : 'folder'"
              :size="12"
              :filled="folder.isPinned"
              class="opacity-75 shrink-0"
            />
            <span class="truncate">{{ folder.name }}</span>
          </span>
          <AppIcon
            v-if="moveMenu.currentFolderId === folder.id"
            name="check"
            :size="13"
            class="text-[var(--accent)] shrink-0"
          />
        </button>
        <div class="my-1 border-t border-[var(--border-subtle)]" />
        <button
          type="button"
          class="flex items-center gap-1.5 w-full px-3 py-1.5 text-left text-[var(--accent)] hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="openCreateFolderModal(moveMenu.targetIds)"
        >
          <AppIcon name="plus" :size="13" />
          <span>{{ t("media.folderNew") }}</span>
        </button>
      </div>
    </Teleport>

    <!-- Create / Rename Folder Modal -->
    <AppModal
      :open="folderModalOpen"
      :title="folderModalMode === 'create' ? t('media.folderCreateTitle') : t('media.folderRenameTitle')"
      width-class="max-w-sm"
      @close="closeFolderModal"
    >
      <form class="space-y-2.5" @submit.prevent="submitFolderModal">
        <input
          ref="folderNameInputRef"
          v-model="folderNameInput"
          type="text"
          :placeholder="t('media.folderNamePlaceholder')"
          class="w-full h-9 px-3 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)] text-[13.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)]"
        />
        <p v-if="folderNameError" class="text-[12px] text-[var(--danger)]">
          {{ folderNameError }}
        </p>
      </form>
      <template #footer>
        <AppButton size="xs" @click="closeFolderModal">{{ t("common.cancel") }}</AppButton>
        <AppButton size="xs" variant="primary" @click="submitFolderModal">{{ t("common.confirm") }}</AppButton>
      </template>
    </AppModal>

    <!-- Delete Folder Confirm Modal (dissolve only; never deletes files) -->
    <AppModal
      :open="Boolean(deleteFolderTarget)"
      :title="deleteFolderTarget ? t('media.folderDeleteTitle', { name: deleteFolderTarget.name }) : ''"
      width-class="max-w-sm"
      @close="deleteFolderTarget = null"
    >
      <p v-if="deleteFolderTarget" class="text-[13.5px] text-[var(--text-secondary)] leading-relaxed">
        {{ t("media.folderDeleteDesc", { n: getCountForFolder(deleteFolderTarget.id) }) }}
      </p>
      <template #footer>
        <AppButton size="xs" @click="deleteFolderTarget = null">{{ t("common.cancel") }}</AppButton>
        <AppButton size="xs" variant="danger" @click="confirmDeleteFolder">{{ t("common.delete") }}</AppButton>
      </template>
    </AppModal>

    <!-- Batch Delete Media Confirm Modal -->
    <AppModal
      :open="batchDeleteConfirmOpen"
      :title="t('media.batchDeleteTitle')"
      width-class="max-w-sm"
      @close="batchDeleteConfirmOpen = false"
    >
      <p class="text-[13.5px] text-[var(--text-secondary)] leading-relaxed">
        {{ t("media.batchDeleteDesc", { n: checkedCount }) }}
      </p>
      <template #footer>
        <AppButton size="xs" @click="batchDeleteConfirmOpen = false">{{ t("common.cancel") }}</AppButton>
        <AppButton size="xs" variant="danger" @click="confirmBatchDelete">{{ t("common.delete") }}</AppButton>
      </template>
    </AppModal>

    <!-- Floating Pointer Drag Ghost Pill -->
    <Teleport to="body">
      <div
        v-if="pointerDrag?.active"
        class="fixed z-[60] pointer-events-none inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-[var(--accent)] text-white text-[12px] font-medium max-w-[220px]"
        style="box-shadow: var(--shadow-popover)"
        :style="{ left: `${pointerDrag.clientX + 12}px`, top: `${pointerDrag.clientY + 12}px` }"
      >
        <AppIcon :name="pointerDrag.kind === 'folder' ? 'folder' : 'media'" :size="13" class="shrink-0" />
        <span class="truncate">{{ pointerDrag.label }}</span>
      </div>
    </Teleport>
  </div>
</template>
