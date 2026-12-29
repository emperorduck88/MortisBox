<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, fallbackToOriginalImage, safeListen, toMediaUrl } from "@/api/tauri";
import { useI18n } from "@/i18n";
import type { ClipboardItem } from "@/types/models";
import AppIcon from "@/components/ui/AppIcon.vue";

const props = defineProps<{ openHotkey: string }>();
const { t } = useI18n();

const items = ref<ClipboardItem[]>([]);
const query = ref("");
const selectedIndex = ref(0);
const hoveredId = ref("");
const loading = ref(false);
const inputRef = ref<HTMLInputElement | null>(null);
const isComposing = ref(false);
const popupActive = ref(false);
const showShortcut = computed(() => props.openHotkey && !query.value && !isComposing.value);

let unlistenClipboard: (() => void) | null = null;
let unlistenPresented: (() => void) | null = null;
let unlistenHidden: (() => void) | null = null;
let unlistenTrayClick: (() => void) | null = null;
let unlistenFocus: (() => void) | null = null;
let refreshTimer: number | null = null;
let blurCloseTimer: number | null = null;
let ignoreNextBlur = false;
let refreshPending = false;
let dirtyWhileHidden = false;
let queryVersion = 0;

const pinnedCount = computed(() => items.value.filter((item) => item.isPinned).length);

function itemLabel(item: ClipboardItem): string {
  if (item.kind === "image") {
    return item.contentText || t("clipboard.imagePreviewTitle");
  }
  if (item.kind === "files") {
    const first = item.contentText.split(/\r?\n/).find(Boolean) || t("clipboard.kindFiles");
    return first;
  }
  return item.contentText || t("clipboard.kindText");
}

function itemMeta(item: ClipboardItem): string {
  if (item.kind === "image") return t("clipboard.kindImage");
  if (item.kind === "files") return t("clipboard.kindFiles");
  return item.sourceApp || t("clipboard.kindText");
}

async function closePopup() {
  deactivatePopup();
  try {
    await api.closeClipboardHistoryPopup();
  } catch {
    // The popup may already have been closed by the native window event.
  }
}

function deactivatePopup() {
  popupActive.value = false;
  hoveredId.value = "";
  window.removeEventListener("blur", onWindowBlur);
  unlistenFocus?.();
  unlistenFocus = null;
  ignoreNextBlur = false;
  if (blurCloseTimer !== null) {
    window.clearTimeout(blurCloseTimer);
    blurCloseTimer = null;
  }
}

function onWindowBlur() {
  if (ignoreNextBlur) {
    ignoreNextBlur = false;
    return;
  }
  if (blurCloseTimer !== null) window.clearTimeout(blurCloseTimer);
  blurCloseTimer = window.setTimeout(() => {
    blurCloseTimer = null;
    if (!ignoreNextBlur) void closePopup();
    else ignoreNextBlur = false;
  }, 140);
}

function registerBlurClose() {
  window.removeEventListener("blur", onWindowBlur);
  window.addEventListener("blur", onWindowBlur);
}

async function registerFocusClose() {
  unlistenFocus?.();
  unlistenFocus = await getCurrentWindow().onFocusChanged(({ payload: focused }) => {
    if (!focused) onWindowBlur();
  });
}

async function refresh() {
  const version = queryVersion;
  loading.value = true;
  try {
    const next = await api.listClipboardItems(query.value, "all", true);
    if (version !== queryVersion) return;
    items.value = next;
    selectedIndex.value = Math.min(selectedIndex.value, Math.max(0, items.value.length - 1));
  } catch {
    if (version !== queryVersion) return;
    items.value = [];
    selectedIndex.value = 0;
  } finally {
    if (version === queryVersion) loading.value = false;
  }
}

function scheduleRefresh() {
  refreshPending = true;
  if (refreshTimer !== null) window.clearTimeout(refreshTimer);
  refreshTimer = window.setTimeout(() => {
    refreshTimer = null;
    refreshPending = false;
    void refresh();
  }, 90);
}

async function copyItem(item: ClipboardItem) {
  try {
    await api.copyClipboardItem(item.id);
    await closePopup();
  } catch {
    // Keep the popup open so the user can retry if clipboard access failed.
  }
}

async function togglePin(item: ClipboardItem) {
  try {
    await api.togglePinClipboardItem(item.id);
  } catch {
    // Ignore a stale item while the clipboard listener is updating the list.
  }
}

function onKeyDown(event: KeyboardEvent) {
  if (!popupActive.value) return;
  if (event.key === "Escape") {
    event.preventDefault();
    void closePopup();
    return;
  }

  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    if (items.value.length === 0) return;
    event.preventDefault();
    const delta = event.key === "ArrowDown" ? 1 : -1;
    selectedIndex.value =
      (selectedIndex.value + delta + items.value.length) % items.value.length;
    return;
  }

  if (
    event.key === "Enter" &&
    !isComposing.value &&
    !loading.value &&
    !refreshPending &&
    items.value[selectedIndex.value]
  ) {
    event.preventDefault();
    void copyItem(items.value[selectedIndex.value]);
  }
}

watch(query, () => {
  if (isComposing.value) return;
  selectedIndex.value = 0;
  queryVersion += 1;
  scheduleRefresh();
});

watch(selectedIndex, async () => {
  await nextTick();
  document
    .querySelector<HTMLElement>(`[data-clipboard-index="${selectedIndex.value}"]`)
    ?.scrollIntoView({ block: "nearest" });
});

onMounted(async () => {
  window.addEventListener("keydown", onKeyDown);
  unlistenPresented = await safeListen("clipboard-history-popup-presented", () => {
    popupActive.value = true;
    ignoreNextBlur = false;
    registerBlurClose();
    void registerFocusClose();
    if (dirtyWhileHidden) {
      dirtyWhileHidden = false;
      void refresh();
    }
  });
  unlistenHidden = await safeListen("clipboard-history-popup-hidden", () => {
    deactivatePopup();
  });
  unlistenTrayClick = await safeListen("clipboard-history-popup-tray-click", () => {
    ignoreNextBlur = true;
    if (blurCloseTimer !== null) {
      window.clearTimeout(blurCloseTimer);
      blurCloseTimer = null;
    }
  });
  unlistenClipboard = await safeListen("clipboard-updated", () => {
    if (popupActive.value) void refresh();
    else dirtyWhileHidden = true;
  });
  await refresh();
  await nextTick();
  inputRef.value?.focus();
  await api.presentClipboardHistoryPopup();
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown);
  deactivatePopup();
  if (refreshTimer !== null) window.clearTimeout(refreshTimer);
  unlistenClipboard?.();
  unlistenPresented?.();
  unlistenHidden?.();
  unlistenTrayClick?.();
});
</script>

<template>
  <div class="clipboard-history-popup w-full h-full p-2.5">
    <div
      class="w-full h-full rounded-[16px] border border-[var(--border-strong)] bg-[var(--bg-surface)] shadow-[var(--shadow-popover)] overflow-hidden flex flex-col"
      @pointerdown.stop
    >
      <div class="px-3 pt-3 pb-2 shrink-0">
        <div
          class="relative h-9 flex items-center gap-2 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] focus-within:border-[var(--accent)]"
        >
          <AppIcon name="search" :size="15" class="text-[var(--text-muted)] shrink-0" />
          <input
            ref="inputRef"
            v-model="query"
            type="text"
            :aria-label="t('clipboard.searchPlaceholder')"
            class="flex-1 min-w-0 bg-transparent outline-none text-[13px] text-[var(--text-primary)]"
            @compositionstart="isComposing = true"
            @compositionend="isComposing = false; queryVersion += 1; scheduleRefresh()"
          />
          <kbd
            :class="{ 'absolute right-2.5 pointer-events-none max-w-[75%] truncate': showShortcut }"
            class="text-[10px] font-mono px-1.5 py-0.5 rounded bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-muted)]"
          >
            {{ showShortcut ? t("clipboard.popupShortcut", { hotkey: openHotkey }) : "Esc" }}
          </kbd>
        </div>
      </div>

      <div class="flex-1 min-h-0 overflow-y-auto px-2 pb-2">
        <div v-if="loading && items.length === 0" class="py-10 text-center text-[12px] text-[var(--text-muted)]">
          {{ t("common.loading") }}
        </div>

        <div v-else-if="items.length === 0" class="py-10 text-center text-[12px] text-[var(--text-muted)]">
          {{ t("clipboard.empty") }}
        </div>

        <div v-else class="space-y-0.5">
          <template v-for="(item, index) in items" :key="item.id">
            <div
              v-if="index === pinnedCount && pinnedCount > 0 && pinnedCount < items.length"
              class="h-px bg-[var(--border-subtle)] my-1.5"
            />
            <button
              type="button"
              :data-clipboard-index="index"
              class="w-full min-h-[48px] flex items-center gap-2.5 px-2 py-1.5 rounded-[10px] text-left transition-colors cursor-pointer group"
              :class="
                selectedIndex === index
                  ? 'bg-[var(--accent-soft)]'
                  : 'hover:bg-[var(--bg-hover)]'
              "
              @mouseenter="selectedIndex = index; hoveredId = item.id"
              @mouseleave="hoveredId = ''"
              @click="copyItem(item)"
            >
              <img
                v-if="item.kind === 'image'"
                :src="toMediaUrl(item.thumbRelPath || item.fileRelPath)"
                :alt="itemLabel(item)"
                loading="lazy"
                decoding="async"
                class="w-10 h-10 object-cover rounded-[7px] border border-[var(--border-subtle)] bg-black/20 shrink-0"
                @error="fallbackToOriginalImage($event, item.fileRelPath)"
              />
              <span
                v-else
                class="w-10 h-10 rounded-[7px] bg-[var(--bg-elevated)] text-[var(--text-secondary)] flex items-center justify-center shrink-0"
              >
                <AppIcon :name="item.kind === 'files' ? 'folder' : 'clipboard'" :size="17" />
              </span>

              <span class="min-w-0 flex-1">
                <span class="block truncate text-[13px] text-[var(--text-primary)] leading-5">
                  {{ itemLabel(item) }}
                </span>
                <span class="block truncate text-[10.5px] leading-4"
                  :class="hoveredId === item.id ? 'text-[var(--accent)]' : 'text-[var(--text-muted)]'">
                  {{ hoveredId === item.id ? t("clipboard.clickToCopy") : itemMeta(item) }}
                </span>
              </span>

              <span
                class="w-6 h-6 rounded-md flex items-center justify-center text-[var(--text-muted)] opacity-0 group-hover:opacity-100 hover:text-[var(--accent)] hover:bg-[var(--bg-elevated)] shrink-0"
                :class="item.isPinned ? '!opacity-100 !text-[var(--accent)]' : ''"
                :title="item.isPinned ? t('clipboard.unpinTitle') : t('clipboard.pinTitle')"
                @mouseenter="hoveredId = ''"
                @mouseleave="hoveredId = item.id"
                @click.stop="togglePin(item)"
              >
                <AppIcon name="arrow-to-top" :size="14" :filled="item.isPinned" />
              </span>
            </button>
          </template>
        </div>
      </div>
    </div>
  </div>
</template>
