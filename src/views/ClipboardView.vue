<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, fallbackToOriginalImage, safeListen, toMediaUrl } from "@/api/tauri";
import { cloneSettings, useAppStore } from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import { formatBytes, formatRelativeTime } from "@/utils/format";
import {
  getFileExt,
  getFileName,
  getParentDir,
  isExecutableFilePath,
  isImageFilePath,
  splitFilePaths,
  toAbsMediaPath,
} from "@/utils/fileHelpers";
import type { ClipboardItem, ImageEditRequest, LocalPathStatus } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppModal from "@/components/ui/AppModal.vue";
import type { PreviewMediaPayload } from "@/components/ui/MediaLightbox.vue";

const emit = defineEmits<{
  preview: [media: PreviewMediaPayload];
  editImage: [req: ImageEditRequest];
  createReminderFromText: [text: string];
  scanQr: [relPath: string];
}>();

const appStore = useAppStore();
const toast = useToastStore();
const { t } = useI18n();

const items = ref<ClipboardItem[]>([]);
const searchQuery = ref("");
const filterKind = ref<"all" | "text" | "image" | "files">("all");
const loading = ref(false);
const pathStatusMap = ref<Record<string, LocalPathStatus>>({});
const pendingExecPath = ref<string | null>(null);
const ctxMenu = ref<{ x: number; y: number; item: ClipboardItem } | null>(null);
const ctxMenuRef = ref<HTMLElement | null>(null);
let unlisten: (() => void) | null = null;
let inspectSeq = 0;

async function refreshPathStatuses(list: ClipboardItem[]) {
  const unique = new Set<string>();
  for (const item of list) {
    if (item.kind !== "files") continue;
    for (const p of splitFilePaths(item.contentText)) {
      unique.add(p);
    }
  }
  const paths = Array.from(unique);
  const seq = ++inspectSeq;
  if (paths.length === 0) {
    pathStatusMap.value = {};
    return;
  }
  try {
    const res = await api.inspectLocalPaths(paths);
    if (seq !== inspectSeq) return;
    const next: Record<string, LocalPathStatus> = {};
    for (const s of res) {
      next[s.path] = s;
    }
    pathStatusMap.value = next;
  } catch {
    // keep optimistic defaults on inspection error
  }
}

function getFilePaths(item: ClipboardItem): string[] {
  return splitFilePaths(item.contentText);
}

function getPathStatus(filePath: string): LocalPathStatus | undefined {
  return pathStatusMap.value[filePath];
}

function isPathMissing(filePath: string): boolean {
  return pathStatusMap.value[filePath]?.exists === false;
}

function isPathDir(filePath: string): boolean {
  return pathStatusMap.value[filePath]?.isDir === true;
}

function isFilesItemMissing(item: ClipboardItem): boolean {
  const paths = getFilePaths(item);
  return paths.length > 0 && paths.every((p) => isPathMissing(p));
}

function firstAccessiblePath(item: ClipboardItem): string | null {
  const paths = getFilePaths(item);
  return paths.find((p) => !isPathMissing(p)) ?? paths[0] ?? null;
}

function fileBadgeLabel(filePath: string): string {
  if (isPathDir(filePath)) return t("clipboard.folderBadge");
  const ext = getFileExt(filePath);
  return ext ? ext.toUpperCase() : t("clipboard.kindFiles");
}

function fileSizeLabel(item: ClipboardItem, singlePath: string): string {
  if (isPathDir(singlePath)) return t("clipboard.folderSizeLabel");
  const sz = getPathStatus(singlePath)?.byteSize || item.byteSize;
  return sz > 0 ? formatBytes(sz) : "—";
}

function isLocalImagePreviewable(filePath: string): boolean {
  return !isPathDir(filePath) && !isPathMissing(filePath) && isImageFilePath(filePath);
}

function isExecNeedsConfirm(filePath: string): boolean {
  return !isPathDir(filePath) && !isPathMissing(filePath) && isExecutableFilePath(filePath);
}

function handlePreviewLocalImage(filePath: string) {
  if (!isLocalImagePreviewable(filePath)) return;
  emit("preview", {
    kind: "image",
    relPath: toAbsMediaPath(filePath),
    title: getFileName(filePath),
  });
}

async function executeOpenPath(filePath: string) {
  const name = getFileName(filePath);
  try {
    await api.openLocalPath(filePath);
    toast.success(t("clipboard.openedToast", { name }));
  } catch (err) {
    toast.error(t("clipboard.openFileFailed", { err: String(err) }));
  }
}

function requestOpenPath(filePath: string) {
  if (!filePath) return;
  const name = getFileName(filePath);
  if (isPathMissing(filePath)) {
    toast.error(t("clipboard.fileMissingToast", { name }));
    return;
  }
  if (isExecNeedsConfirm(filePath)) {
    pendingExecPath.value = filePath;
    return;
  }
  void executeOpenPath(filePath);
}

async function handleRevealPath(filePath: string) {
  if (!filePath) return;
  const name = getFileName(filePath);
  if (isPathMissing(filePath)) {
    toast.error(t("clipboard.fileMissingToast", { name }));
    return;
  }
  try {
    await api.openFolderInExplorer(filePath);
    toast.info(t("clipboard.revealedToast", { name }));
  } catch (err) {
    toast.error(t("clipboard.revealFailed", { err: String(err) }));
  }
}

function handleFilesCardDblClick(item: ClipboardItem) {
  const paths = getFilePaths(item);
  if (paths.length === 0) return;
  if (paths.length === 1) {
    requestOpenPath(paths[0]);
    return;
  }
  const target = firstAccessiblePath(item);
  if (target) {
    void handleRevealPath(target);
  }
}

function confirmExecRun() {
  const target = pendingExecPath.value;
  pendingExecPath.value = null;
  if (target) {
    void executeOpenPath(target);
  }
}

function confirmExecReveal() {
  const target = pendingExecPath.value;
  pendingExecPath.value = null;
  if (target) {
    void handleRevealPath(target);
  }
}

const kindLabels = computed<Record<string, string>>(() => ({
  text: t("clipboard.kindText"),
  image: t("clipboard.kindImage"),
  files: t("clipboard.kindFiles"),
}));

const filterTabs = computed(() => [
  { k: "all", l: t("clipboard.kindAll") },
  { k: "text", l: t("clipboard.kindText") },
  { k: "image", l: t("clipboard.kindImage") },
  { k: "files", l: t("clipboard.kindFiles") },
]);

async function refresh() {
  loading.value = true;
  try {
    const next = await api.listClipboardItems(searchQuery.value, filterKind.value);
    items.value = next;
    void refreshPathStatuses(next);
  } catch {
    items.value = [];
    pathStatusMap.value = {};
  } finally {
    loading.value = false;
  }
}

watch([searchQuery, filterKind], () => {
  void refresh();
});

function openContextMenu(ev: MouseEvent, item: ClipboardItem) {
  ev.preventDefault();
  const estW = 200;
  const estH = 260;
  const pad = 10;
  const clickX = ev.clientX;
  const clickY = ev.clientY;
  const initX =
    clickX + estW > window.innerWidth - pad
      ? Math.max(pad, window.innerWidth - estW - pad)
      : clickX;
  const initY =
    clickY + estH > window.innerHeight - pad
      ? Math.max(pad, clickY - estH)
      : clickY;
  ctxMenu.value = { x: initX, y: initY, item };

  void nextTick(() => {
    const el = ctxMenuRef.value;
    if (!el || !ctxMenu.value) return;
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
    ctxMenu.value = { ...ctxMenu.value, x, y };
  });
}

function closeContextMenu() {
  ctxMenu.value = null;
}

function runCtxAction(action: (item: ClipboardItem) => void) {
  const target = ctxMenu.value?.item;
  closeContextMenu();
  if (!target) return;
  action(target);
}

function onWindowKeyDown(ev: KeyboardEvent) {
  if (ev.key === "Escape" && ctxMenu.value) {
    ev.preventDefault();
    ev.stopPropagation();
    closeContextMenu();
  }
}

onMounted(async () => {
  window.addEventListener("pointerdown", closeContextMenu);
  window.addEventListener("keydown", onWindowKeyDown, true);
  window.addEventListener("resize", closeContextMenu);
  await refresh();
  unlisten = await safeListen("clipboard-updated", () => {
    void refresh();
  });
});

onBeforeUnmount(() => {
  window.removeEventListener("pointerdown", closeContextMenu);
  window.removeEventListener("keydown", onWindowKeyDown, true);
  window.removeEventListener("resize", closeContextMenu);
  unlisten?.();
});

async function handleCopy(item: ClipboardItem) {
  try {
    await api.copyClipboardItem(item.id);
    if (item.kind === "files" && isFilesItemMissing(item)) {
      toast.info(t("clipboard.copiedPathFallback"));
    } else {
      toast.success(t("clipboard.copiedBack"));
    }
  } catch (err) {
    toast.error(t("clipboard.copyFailed", { err: String(err) }));
  }
}

async function handleTogglePin(item: ClipboardItem) {
  try {
    const updated = await api.togglePinClipboardItem(item.id);
    toast.success(updated.isPinned ? t("clipboard.pinnedToast") : t("clipboard.unpinnedToast"));
    await refresh();
  } catch (err) {
    toast.error(t("clipboard.opFailed", { err: String(err) }));
  }
}

async function handleDelete(item: ClipboardItem) {
  try {
    await api.deleteClipboardItem(item.id);
    items.value = items.value.filter((x) => x.id !== item.id);
    toast.info(t("clipboard.deletedToast"));
  } catch (err) {
    toast.error(t("clipboard.deleteFailed", { err: String(err) }));
  }
}

async function handleToNote(item: ClipboardItem) {
  try {
    await api.clipboardItemToNote(item.id);
    toast.success(t("clipboard.savedToNote"));
  } catch (err) {
    toast.error(t("clipboard.toNoteFailed", { err: String(err) }));
  }
}

function handleEditImage(item: ClipboardItem) {
  if (item.kind !== "image" || !item.fileRelPath) return;
  emit("editImage", {
    relPath: item.fileRelPath,
    title: item.contentText
      ? `${t("clipboard.imagePreviewTitle")} (${item.contentText})`
      : t("clipboard.imagePreviewTitle"),
    source: { kind: "clipboard", id: item.id },
  });
}

async function handlePinToScreen(item: ClipboardItem) {
  try {
    if (item.kind === "image" && item.fileRelPath) {
      await api.openPinFromFile(item.fileRelPath);
    } else if (item.contentText) {
      await api.openPinFromText(item.contentText);
    } else {
      return;
    }
    toast.success(t("clipboard.pinnedToScreen"));
  } catch (err) {
    toast.error(t("main.pinFailed", { err: String(err) }));
  }
}

async function handleClearAll() {
  try {
    await api.clearClipboardHistory();
    await refresh();
    toast.success(t("clipboard.cleared"));
  } catch (err) {
    toast.error(t("clipboard.clearFailed", { err: String(err) }));
  }
}

async function handleOpenUrl(url: string) {
  try {
    await api.openUrlInBrowser(url);
  } catch (err) {
    toast.error(t("clipboard.openUrlFailed", { err: String(err) }));
  }
}

async function togglePaused() {
  try {
    const next = cloneSettings(appStore.settings);
    next.clipboard.paused = !next.clipboard.paused;
    await appStore.updateSettings(next);
    toast.info(next.clipboard.paused ? t("clipboard.pausedToast") : t("clipboard.resumedToast"));
  } catch (err) {
    toast.error(t("clipboard.updateFailed", { err: String(err) }));
  }
}
</script>

<template>
  <div class="h-full flex flex-col gap-4">
    <!-- Page title row -->
    <div class="flex items-center justify-between gap-3">
      <div class="flex items-baseline gap-2.5">
        <h1 class="text-[20px] font-bold tracking-tight text-[var(--text-primary)]">
          {{ t("clipboard.title") }}
        </h1>
        <span class="text-[12.5px] font-mono text-[var(--text-muted)]">
          {{ items.length }} / {{ appStore.settings.clipboard.maxItems }}
        </span>
      </div>

      <div class="flex items-center gap-2">
        <AppButton
          size="xs"
          :active="appStore.settings.clipboard.paused"
          @click="togglePaused"
        >
          <AppIcon :name="appStore.settings.clipboard.paused ? 'play' : 'pause'" :size="13" />
          {{ appStore.settings.clipboard.paused ? t("clipboard.resumeWatch") : t("clipboard.pauseWatch") }}
        </AppButton>

        <AppButton size="xs" variant="danger" @click="handleClearAll">
          <AppIcon name="trash" :size="13" /> {{ t("common.clear") }}
        </AppButton>
      </div>
    </div>

    <!-- Search & Filter Bar -->
    <div class="flex flex-wrap items-center gap-2.5">
      <div
        class="flex-1 min-w-[200px] flex items-center gap-2 px-3 h-9 rounded-[10px] bg-[var(--bg-surface)] border border-[var(--border-subtle)] focus-within:border-[var(--accent)] transition-colors"
      >
        <AppIcon name="search" :size="15" class="text-[var(--text-muted)]" />
        <input
          v-model="searchQuery"
          type="text"
          :aria-label="t('clipboard.searchPlaceholder')"
          class="flex-1 bg-transparent outline-none text-[13.5px] text-[var(--text-primary)]"
        />
      </div>

      <div class="flex items-center rounded-[10px] bg-[var(--bg-surface)] border border-[var(--border-subtle)] p-1 gap-0.5">
        <button
          v-for="tab in filterTabs"
          :key="tab.k"
          type="button"
          class="px-3 py-1 text-[12.5px] rounded-[7px] font-medium cursor-pointer transition-colors"
          :class="
            filterKind === tab.k
              ? 'bg-[var(--accent)] text-white'
              : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
          "
          @click="filterKind = tab.k as typeof filterKind"
        >
          {{ tab.l }}
        </button>
      </div>
    </div>

    <!-- History Cards List -->
    <div
      class="flex-1 overflow-y-auto space-y-2.5 pr-1"
      @scroll="closeContextMenu"
    >
      <div
        v-if="!loading && items.length === 0"
        class="h-full flex flex-col items-center justify-center text-[var(--text-muted)] gap-2.5"
      >
        <AppIcon name="clipboard" :size="34" class="opacity-45" />
        <p class="text-[14px]">{{ t("clipboard.empty") }}</p>
      </div>

      <div
        v-for="item in items"
        :key="item.id"
        class="panel-card p-3.5 hover:border-[var(--border-strong)] transition-colors group"
        :class="ctxMenu?.item.id === item.id ? '!border-[var(--accent)]/60' : ''"
        @contextmenu="openContextMenu($event, item)"
      >
        <div class="flex items-start justify-between gap-4">
          <div class="flex-1 min-w-0">
            <!-- Image preview -->
            <div v-if="item.kind === 'image'" class="flex items-center gap-3.5">
              <img
                :src="toMediaUrl(item.thumbRelPath || item.fileRelPath)"
                class="w-28 h-20 object-cover rounded-lg border border-[var(--border-subtle)] cursor-pointer bg-black/25 shrink-0"
                @error="fallbackToOriginalImage($event, item.fileRelPath)"
                @click="
                  emit('preview', {
                    kind: 'image',
                    relPath: item.fileRelPath,
                    title: item.contentText
                      ? `${t('clipboard.imagePreviewTitle')} (${item.contentText})`
                      : t('clipboard.imagePreviewTitle'),
                    editSource: { kind: 'clipboard', id: item.id },
                  })
                "
              />
              <div class="space-y-1 min-w-0">
                <div
                  v-if="item.contentText"
                  class="font-mono text-[13px] font-medium text-[var(--text-primary)]"
                >
                  {{ item.contentText }}
                </div>
                <div class="text-[12.5px] text-[var(--text-muted)]">
                  {{ formatBytes(item.byteSize) }}
                </div>
              </div>
            </div>

            <!-- Files preview -->
            <div
              v-else-if="item.kind === 'files'"
              class="select-none"
              :class="isFilesItemMissing(item) ? 'opacity-75' : 'cursor-pointer'"
              :title="isFilesItemMissing(item) ? t('clipboard.fileMissingBadge') : t('clipboard.dblClickOpenTitle')"
              @dblclick="handleFilesCardDblClick(item)"
            >
              <!-- Single file / folder -->
              <div
                v-if="getFilePaths(item).length === 1"
                class="flex items-start gap-3 min-w-0"
              >
                <img
                  v-if="isLocalImagePreviewable(getFilePaths(item)[0])"
                  :src="toMediaUrl(toAbsMediaPath(getFilePaths(item)[0]))"
                  class="w-24 h-16 object-cover rounded-lg border border-[var(--border-subtle)] cursor-pointer bg-black/25 shrink-0"
                  :title="t('clipboard.previewImageTitle')"
                  @click.stop="handlePreviewLocalImage(getFilePaths(item)[0])"
                  @dblclick.stop
                />
                <div
                  v-else
                  class="w-11 h-11 rounded-xl border border-[var(--border-subtle)] flex items-center justify-center shrink-0"
                  :class="
                    isPathMissing(getFilePaths(item)[0])
                      ? 'bg-[var(--bg-elevated)]/60 text-[var(--text-muted)]'
                      : isExecNeedsConfirm(getFilePaths(item)[0])
                        ? 'bg-[var(--warning)]/12 text-[var(--warning)]'
                        : 'bg-[var(--bg-elevated)] text-[var(--text-primary)]'
                  "
                >
                  <AppIcon
                    :name="
                      isPathMissing(getFilePaths(item)[0])
                        ? 'file'
                        : isPathDir(getFilePaths(item)[0])
                          ? 'folder'
                          : isExecNeedsConfirm(getFilePaths(item)[0])
                            ? 'terminal'
                            : 'file'
                    "
                    :size="20"
                  />
                </div>
                <div class="min-w-0 flex-1">
                  <div class="flex flex-wrap items-center gap-1.5 min-w-0">
                    <span
                      class="text-[14px] font-semibold truncate"
                      :class="
                        isPathMissing(getFilePaths(item)[0])
                          ? 'line-through text-[var(--text-muted)]'
                          : 'text-[var(--text-primary)]'
                      "
                    >
                      {{ getFileName(getFilePaths(item)[0]) }}
                    </span>
                    <span
                      class="px-1.5 py-0.5 rounded bg-[var(--bg-elevated)] text-[var(--text-muted)] text-[11.5px] font-mono shrink-0"
                    >
                      {{ fileBadgeLabel(getFilePaths(item)[0]) }}
                    </span>
                    <span
                      v-if="isExecNeedsConfirm(getFilePaths(item)[0])"
                      class="px-1.5 py-0.5 rounded bg-[var(--warning)]/15 text-[var(--warning)] text-[11.5px] font-medium shrink-0"
                    >
                      {{ t("clipboard.execConfirmBadge") }}
                    </span>
                    <span
                      v-if="isPathMissing(getFilePaths(item)[0])"
                      class="px-1.5 py-0.5 rounded bg-[var(--danger)]/12 text-[var(--danger)] text-[11.5px] font-medium shrink-0"
                    >
                      {{ t("clipboard.fileMissingBadge") }}
                    </span>
                  </div>
                  <div class="text-[12px] font-mono text-[var(--text-muted)] truncate mt-0.5">
                    {{ getParentDir(getFilePaths(item)[0]) }}
                  </div>
                  <div class="text-[12px] text-[var(--text-muted)] mt-0.5">
                    {{ fileSizeLabel(item, getFilePaths(item)[0]) }}
                  </div>
                </div>
              </div>

              <!-- Multiple files -->
              <div v-else class="flex items-start gap-3 min-w-0">
                <div
                  class="w-11 h-11 rounded-xl border border-[var(--border-subtle)] flex items-center justify-center shrink-0"
                  :class="
                    isFilesItemMissing(item)
                      ? 'bg-[var(--bg-elevated)]/60 text-[var(--text-muted)]'
                      : 'bg-[var(--bg-elevated)] text-[var(--text-primary)]'
                  "
                >
                  <AppIcon name="layers" :size="20" />
                </div>
                <div class="min-w-0 flex-1">
                  <div class="flex flex-wrap items-center gap-1.5 min-w-0">
                    <span
                      class="text-[14px] font-semibold truncate"
                      :class="
                        isFilesItemMissing(item)
                          ? 'line-through text-[var(--text-muted)]'
                          : 'text-[var(--text-primary)]'
                      "
                    >
                      {{
                        t("clipboard.multiFileTitle", {
                          name: getFileName(getFilePaths(item)[0] || ""),
                          n: getFilePaths(item).length,
                        })
                      }}
                    </span>
                    <span
                      class="px-1.5 py-0.5 rounded bg-[var(--bg-elevated)] text-[var(--text-muted)] text-[11.5px] font-mono shrink-0"
                    >
                      {{ t("clipboard.multiFileCount", { n: getFilePaths(item).length }) }}
                    </span>
                    <span
                      v-if="isFilesItemMissing(item)"
                      class="px-1.5 py-0.5 rounded bg-[var(--danger)]/12 text-[var(--danger)] text-[11.5px] font-medium shrink-0"
                    >
                      {{ t("clipboard.fileMissingBadge") }}
                    </span>
                  </div>
                  <div class="mt-1 space-y-0.5">
                    <button
                      v-for="fp in getFilePaths(item).slice(0, 3)"
                      :key="fp"
                      type="button"
                      class="w-full flex items-center gap-1.5 text-left text-[12px] font-mono rounded px-1.5 py-0.5 transition-colors"
                      :class="
                        isPathMissing(fp)
                          ? 'text-[var(--text-muted)] line-through opacity-75 cursor-not-allowed'
                          : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] cursor-pointer'
                      "
                      :title="fp"
                      @click.stop="requestOpenPath(fp)"
                      @dblclick.stop
                    >
                      <span class="truncate">{{ getFileName(fp) }}</span>
                      <span
                        v-if="isExecNeedsConfirm(fp)"
                        class="text-[11px] px-1 rounded bg-[var(--warning)]/15 text-[var(--warning)] shrink-0"
                      >
                        {{ t("clipboard.scriptBadge") }}
                      </span>
                    </button>
                    <div
                      v-if="getFilePaths(item).length > 3"
                      class="px-1.5 text-[12px] text-[var(--text-muted)]"
                    >
                      {{ t("clipboard.multiFileMore", { n: getFilePaths(item).length - 3 }) }}
                    </div>
                  </div>
                  <div v-if="item.byteSize > 0" class="text-[12px] text-[var(--text-muted)] mt-1">
                    {{ t("clipboard.multiFileTotalSize", { size: formatBytes(item.byteSize) }) }}
                  </div>
                </div>
              </div>
            </div>

            <!-- Text preview -->
            <div
              v-else
              class="text-[14px] leading-relaxed text-[var(--text-primary)] whitespace-pre-wrap break-all line-clamp-3 selectable cursor-pointer"
              @dblclick="handleCopy(item)"
            >
              {{ item.contentText || item.fileRelPath }}
            </div>

            <div class="mt-2.5 flex flex-wrap items-center gap-2 text-[12px] text-[var(--text-muted)]">
              <span
                class="px-2 py-0.5 rounded-md bg-[var(--bg-elevated)] text-[var(--text-secondary)] font-medium"
              >
                {{ kindLabels[item.kind] || item.kind }}
              </span>
              <span v-if="item.sourceApp">{{ item.sourceApp }}</span>
              <span>{{ formatRelativeTime(item.createdAt) }}</span>
              <span v-if="item.isPinned" class="text-[var(--accent)] font-semibold">
                {{ t("common.pinned") }}
              </span>
              <span v-if="item.kind === 'files' && isFilesItemMissing(item)">
                · {{ t("clipboard.fileMissingCopyHint") }}
              </span>
            </div>
          </div>

          <!-- Actions: [Copy] | Type-specific | Send to | Manage -->
          <div class="flex items-center gap-0.5 shrink-0">
            <AppButton
              size="xs"
              class="h-7"
              :title="t('clipboard.copyTitle')"
              @click="handleCopy(item)"
            >
              <AppIcon name="copy" :size="14" /> {{ t("common.copy") }}
            </AppButton>

            <!-- Type-specific actions -->
            <template
              v-if="
                item.kind === 'files' ||
                (item.kind === 'image' && item.fileRelPath) ||
                item.detectedUrl
              "
            >
              <span class="w-px h-4 bg-[var(--border-subtle)] mx-1 shrink-0" />
              <AppButton
                v-if="item.kind === 'files'"
                size="xs"
                variant="ghost"
                class="w-7 h-7 !p-0"
                :disabled="isFilesItemMissing(item)"
                :title="t('clipboard.openFileTitle')"
                @click="
                  (() => {
                    const p = firstAccessiblePath(item);
                    if (p) requestOpenPath(p);
                  })()
                "
              >
                <AppIcon name="external-link" :size="14" />
              </AppButton>
              <AppButton
                v-if="item.kind === 'files'"
                size="xs"
                variant="ghost"
                class="w-7 h-7 !p-0"
                :disabled="isFilesItemMissing(item)"
                :title="t('clipboard.revealFileTitle')"
                @click="
                  (() => {
                    const p = firstAccessiblePath(item);
                    if (p) void handleRevealPath(p);
                  })()
                "
              >
                <AppIcon name="folder-open" :size="14" />
              </AppButton>
              <AppButton
                v-if="item.kind === 'image' && item.fileRelPath"
                size="xs"
                variant="ghost"
                class="w-7 h-7 !p-0"
                :title="t('clipboard.editTitle')"
                @click="handleEditImage(item)"
              >
                <AppIcon name="edit" :size="14" />
              </AppButton>
              <AppButton
                v-if="item.kind === 'image' && item.fileRelPath"
                size="xs"
                variant="ghost"
                class="w-7 h-7 !p-0"
                :title="t('clipboard.scanQrTitle')"
                @click="emit('scanQr', item.fileRelPath)"
              >
                <AppIcon name="qrcode" :size="14" />
              </AppButton>
              <AppButton
                v-if="item.detectedUrl"
                size="xs"
                variant="ghost"
                class="w-7 h-7 !p-0 !text-[var(--accent)]"
                :title="t('clipboard.openUrlTitle')"
                @click="handleOpenUrl(item.detectedUrl)"
              >
                <AppIcon name="globe" :size="14" />
              </AppButton>
            </template>

            <!-- Send-to actions -->
            <template v-if="item.kind !== 'files'">
              <span class="w-px h-4 bg-[var(--border-subtle)] mx-1 shrink-0" />
              <AppButton
                size="xs"
                variant="ghost"
                class="w-7 h-7 !p-0"
                :title="t('clipboard.pinToScreen')"
                @click="handlePinToScreen(item)"
              >
                <AppIcon name="pin" :size="14" />
              </AppButton>
              <AppButton
                size="xs"
                variant="ghost"
                class="w-7 h-7 !p-0"
                :title="t('clipboard.toNoteTitle')"
                @click="handleToNote(item)"
              >
                <AppIcon name="note" :size="14" />
              </AppButton>
              <AppButton
                v-if="item.kind === 'text' && item.contentText"
                size="xs"
                variant="ghost"
                class="w-7 h-7 !p-0"
                :title="t('clipboard.toReminderTitle')"
                @click="emit('createReminderFromText', item.contentText.slice(0, 80))"
              >
                <AppIcon name="bell" :size="14" />
              </AppButton>
            </template>

            <!-- Manage actions -->
            <span class="w-px h-4 bg-[var(--border-subtle)] mx-1 shrink-0" />
            <AppButton
              size="xs"
              variant="ghost"
              class="w-7 h-7 !p-0"
              :active="item.isPinned"
              :title="item.isPinned ? t('clipboard.unpinTitle') : t('clipboard.pinTitle')"
              @click="handleTogglePin(item)"
            >
              <AppIcon name="arrow-to-top" :size="14" :filled="item.isPinned" />
            </AppButton>
            <AppButton
              size="xs"
              variant="ghost"
              class="w-7 h-7 !p-0"
              :title="t('common.delete')"
              @click="handleDelete(item)"
            >
              <AppIcon name="trash" :size="14" />
            </AppButton>
          </div>
        </div>
      </div>
    </div>

    <!-- Context Menu -->
    <Teleport to="body">
      <div
        v-if="ctxMenu"
        ref="ctxMenuRef"
        class="fixed z-50 w-max min-w-[168px] max-w-[calc(100vw-20px)] max-h-[85vh] overflow-y-auto py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px] text-[var(--text-primary)]"
        style="box-shadow: var(--shadow-popover)"
        :style="{ left: `${ctxMenu.x}px`, top: `${ctxMenu.y}px` }"
        @pointerdown.stop
        @click.stop
        @contextmenu.prevent
      >
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => void handleCopy(target))"
        >
          <AppIcon name="copy" :size="13" />
          <span>{{ t("clipboard.copyTitle") }}</span>
        </button>
        <div
          v-if="
            (ctxMenu.item.kind === 'files' && !isFilesItemMissing(ctxMenu.item)) ||
            (ctxMenu.item.kind === 'image' && ctxMenu.item.fileRelPath) ||
            ctxMenu.item.detectedUrl
          "
          class="my-1 border-t border-[var(--border-subtle)]"
        />
        <button
          v-if="ctxMenu.item.kind === 'files' && !isFilesItemMissing(ctxMenu.item)"
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="
            runCtxAction((target) => {
              const p = firstAccessiblePath(target);
              if (p) requestOpenPath(p);
            })
          "
        >
          <AppIcon name="external-link" :size="13" />
          <span>{{ t("clipboard.openFileTitle") }}</span>
        </button>
        <button
          v-if="ctxMenu.item.kind === 'files' && !isFilesItemMissing(ctxMenu.item)"
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="
            runCtxAction((target) => {
              const p = firstAccessiblePath(target);
              if (p) void handleRevealPath(p);
            })
          "
        >
          <AppIcon name="folder-open" :size="13" />
          <span>{{ t("clipboard.revealFileTitle") }}</span>
        </button>
        <button
          v-if="ctxMenu.item.kind === 'image' && ctxMenu.item.fileRelPath"
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => handleEditImage(target))"
        >
          <AppIcon name="edit" :size="13" />
          <span>{{ t("clipboard.editTitle") }}</span>
        </button>
        <button
          v-if="ctxMenu.item.kind === 'image' && ctxMenu.item.fileRelPath"
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => target.fileRelPath && emit('scanQr', target.fileRelPath))"
        >
          <AppIcon name="qrcode" :size="13" />
          <span>{{ t("clipboard.scanQrTitle") }}</span>
        </button>
        <button
          v-if="ctxMenu.item.detectedUrl"
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap text-[var(--accent)] hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => target.detectedUrl && void handleOpenUrl(target.detectedUrl))"
        >
          <AppIcon name="globe" :size="13" />
          <span>{{ t("clipboard.openUrlTitle") }}</span>
        </button>
        <div class="my-1 border-t border-[var(--border-subtle)]" />
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => void handlePinToScreen(target))"
        >
          <AppIcon name="pin" :size="13" />
          <span>{{ t("clipboard.pinToScreen") }}</span>
        </button>
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => void handleToNote(target))"
        >
          <AppIcon name="note" :size="13" />
          <span>{{ t("clipboard.toNoteTitle") }}</span>
        </button>
        <button
          v-if="ctxMenu.item.kind !== 'image' && ctxMenu.item.contentText"
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="
            runCtxAction(
              (target) =>
                target.contentText &&
                emit('createReminderFromText', target.contentText.slice(0, 80))
            )
          "
        >
          <AppIcon name="bell" :size="13" />
          <span>{{ t("clipboard.toReminderTitle") }}</span>
        </button>
        <div class="my-1 border-t border-[var(--border-subtle)]" />
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => void handleTogglePin(target))"
        >
          <AppIcon name="arrow-to-top" :size="13" :filled="ctxMenu.item.isPinned" />
          <span>{{
            ctxMenu.item.isPinned ? t("clipboard.unpinTitle") : t("clipboard.pinTitle")
          }}</span>
        </button>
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

    <!-- Executable file confirmation dialog -->
    <AppModal
      :open="Boolean(pendingExecPath)"
      :title="t('clipboard.execConfirmTitle')"
      width-class="max-w-md"
      @close="pendingExecPath = null"
    >
      <div class="flex items-start gap-3">
        <div
          class="w-9 h-9 rounded-lg bg-[var(--warning)]/15 text-[var(--warning)] flex items-center justify-center shrink-0"
        >
          <AppIcon name="alert-triangle" :size="18" />
        </div>
        <div class="min-w-0 space-y-2">
          <div class="text-[12.5px] font-mono text-[var(--text-primary)] break-all">
            {{ pendingExecPath }}
          </div>
          <p class="text-[13px] text-[var(--text-secondary)] leading-relaxed">
            {{ t("clipboard.execConfirmDesc") }}
          </p>
        </div>
      </div>
      <template #footer>
        <AppButton size="sm" @click="pendingExecPath = null">
          {{ t("common.cancel") }}
        </AppButton>
        <AppButton size="sm" @click="confirmExecReveal">
          <AppIcon name="folder-open" :size="13" /> {{ t("clipboard.execConfirmReveal") }}
        </AppButton>
        <AppButton
          size="sm"
          class="!bg-[var(--warning)] !text-black !border-[var(--warning)] hover:opacity-90"
          @click="confirmExecRun"
        >
          {{ t("clipboard.execConfirmRun") }}
        </AppButton>
      </template>
    </AppModal>
  </div>
</template>
