<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, fallbackToOriginalImage, safeListen, toMediaUrl } from "@/api/tauri";
import { cloneSettings, useAppStore } from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import { formatBytes, formatRelativeTime } from "@/utils/format";
import type { ClipboardItem, ImageEditRequest } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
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
const ctxMenu = ref<{ x: number; y: number; item: ClipboardItem } | null>(null);
const ctxMenuRef = ref<HTMLElement | null>(null);
let unlisten: (() => void) | null = null;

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
    items.value = await api.listClipboardItems(searchQuery.value, filterKind.value);
  } catch {
    items.value = [];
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
    toast.success(t("clipboard.copiedBack"));
  } catch (err) {
    toast.error(t("clipboard.copyFailed", { err: String(err) }));
  }
}

async function handleTogglePin(item: ClipboardItem) {
  try {
    await api.togglePinClipboardItem(item.id);
    await refresh();
  } catch (err) {
    toast.error(t("clipboard.opFailed", { err: String(err) }));
  }
}

async function handleDelete(item: ClipboardItem) {
  try {
    await api.deleteClipboardItem(item.id);
    items.value = items.value.filter((x) => x.id !== item.id);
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

            <!-- Text / Files preview -->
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
            </div>
          </div>

          <!-- Actions -->
          <div class="flex items-center gap-1 shrink-0">
            <AppButton
              size="xs"
              :title="t('clipboard.copyTitle')"
              @click="handleCopy(item)"
            >
              <AppIcon name="copy" :size="13" /> {{ t("common.copy") }}
            </AppButton>
            <AppButton
              v-if="item.kind === 'image' && item.fileRelPath"
              size="xs"
              variant="ghost"
              :title="t('clipboard.editTitle')"
              @click="handleEditImage(item)"
            >
              <AppIcon name="edit" :size="14" />
            </AppButton>
            <AppButton
              v-if="item.kind === 'image' && item.fileRelPath"
              size="xs"
              variant="ghost"
              :title="t('clipboard.scanQrTitle')"
              @click="emit('scanQr', item.fileRelPath)"
            >
              <AppIcon name="qrcode" :size="14" />
            </AppButton>
            <AppButton
              size="xs"
              variant="ghost"
              :title="t('clipboard.pinToScreen')"
              @click="handlePinToScreen(item)"
            >
              <AppIcon name="external-link" :size="14" />
            </AppButton>
            <AppButton
              size="xs"
              variant="ghost"
              :title="t('clipboard.toNoteTitle')"
              @click="handleToNote(item)"
            >
              <AppIcon name="note" :size="14" />
            </AppButton>
            <AppButton
              v-if="item.kind !== 'image' && item.contentText"
              size="xs"
              variant="ghost"
              :title="t('clipboard.toReminderTitle')"
              @click="emit('createReminderFromText', item.contentText.slice(0, 80))"
            >
              <AppIcon name="bell" :size="14" />
            </AppButton>
            <AppButton
              size="xs"
              variant="ghost"
              :active="item.isPinned"
              :title="t('clipboard.pinTitle')"
              @click="handleTogglePin(item)"
            >
              <AppIcon name="pin" :size="14" />
            </AppButton>
            <AppButton
              size="xs"
              variant="ghost"
              :title="t('common.delete')"
              @click="handleDelete(item)"
            >
              <AppIcon name="trash" :size="14" />
            </AppButton>
            <AppButton
              v-if="item.detectedUrl"
              size="xs"
              variant="ghost"
              class="!text-[var(--accent)]"
              :title="t('clipboard.openUrlTitle')"
              @click="handleOpenUrl(item.detectedUrl)"
            >
              <AppIcon name="globe" :size="14" />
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
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => void handlePinToScreen(target))"
        >
          <AppIcon name="external-link" :size="13" />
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
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => void handleTogglePin(target))"
        >
          <AppIcon name="pin" :size="13" />
          <span>{{
            ctxMenu.item.isPinned ? t("clipboard.unpinTitle") : t("clipboard.pinTitle")
          }}</span>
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
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap text-[var(--danger)] hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="runCtxAction((target) => void handleDelete(target))"
        >
          <AppIcon name="trash" :size="13" />
          <span>{{ t("common.delete") }}</span>
        </button>
      </div>
    </Teleport>
  </div>
</template>
