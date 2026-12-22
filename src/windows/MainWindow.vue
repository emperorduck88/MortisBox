<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, onMounted, ref } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { api, isTauriEnv } from "@/api/tauri";
import { useI18n } from "@/i18n";
import { cloneSettings, useAppStore, type NavTab } from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { formatBytes, formatDuration } from "@/utils/format";
import type { NoteItem, TempOrphanItem } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppModal from "@/components/ui/AppModal.vue";
import MediaLightbox, {
  type PreviewMediaPayload,
} from "@/components/ui/MediaLightbox.vue";
import ClipboardView from "@/views/ClipboardView.vue";
import NotesView from "@/views/NotesView.vue";
import RemindersView from "@/views/RemindersView.vue";
import MediaLibraryView from "@/views/MediaLibraryView.vue";
import QrCodeView from "@/views/QrCodeView.vue";
import StorageView from "@/views/StorageView.vue";
import SettingsView from "@/views/SettingsView.vue";

// Lazy-loaded so disabling the Network Proxy module incurs zero JS/DOM overhead
const ProxyView = defineAsyncComponent(() => import("@/views/ProxyView.vue"));

const appStore = useAppStore();
const toast = useToastStore();
const { t } = useI18n();

const previewMedia = ref<PreviewMediaPayload | null>(null);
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

const navItems = computed(() => {
  const m = appStore.settings.modules;
  const list: Array<{ key: NavTab; label: string; icon: string }> = [];
  if (m.clipboard) list.push({ key: "clipboard", label: t("nav.clipboard"), icon: "clipboard" });
  if (m.notes) list.push({ key: "notes", label: t("nav.notes"), icon: "note" });
  if (m.reminders) list.push({ key: "reminders", label: t("nav.reminders"), icon: "bell" });
  list.push({ key: "media", label: t("nav.media"), icon: "media" });
  if (m.qrcode) list.push({ key: "qrcode", label: t("nav.qrcode"), icon: "qrcode" });
  if (m.proxy) list.push({ key: "proxy", label: t("nav.proxy"), icon: "network" });
  return list;
});

const isLightActive = computed(() => {
  if (appStore.settings.theme === "light") return true;
  if (appStore.settings.theme === "dark") return false;
  return (
    typeof window !== "undefined" &&
    window.matchMedia("(prefers-color-scheme: light)").matches
  );
});

onMounted(async () => {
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
  unlistenResize?.();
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
    next.theme = isLightActive.value ? "dark" : "light";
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

async function handleLightboxOcr(relPath: string) {
  try {
    const res = await api.runNativeOcrOnFile(relPath);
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
    const res = await api.decodeQrFromFile(relPath);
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
    await api.openPinFromFile(relPath);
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
  await navigator.clipboard?.writeText(ocrResultText.value);
  toast.success(t("main.ocrCopied"));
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
              :title="isLightActive ? t('nav.toggleDark') : t('nav.toggleLight')"
              @click="quickToggleTheme"
            >
              <AppIcon :name="isLightActive ? 'moon' : 'sun'" :size="15" />
            </button>
            <button
              type="button"
              class="p-1.5 rounded-lg transition-colors cursor-pointer"
              :class="
                appStore.settings.alwaysOnTop
                  ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                  : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
              "
              :title="t('nav.alwaysOnTop')"
              @click="appStore.toggleAlwaysOnTop()"
            >
              <AppIcon name="pin" :size="15" />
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
              <AppIcon name="camera" :size="17" class="text-[var(--accent)]" />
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
                :size="17"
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
        <div class="flex-1 min-h-0 overflow-y-auto space-y-1 pr-0.5 -mr-0.5">
          <button
            v-for="item in navItems"
            :key="item.key"
            type="button"
            class="w-full flex items-center gap-2.5 px-3 py-2 rounded-[10px] text-[14px] transition-colors cursor-pointer"
            :class="
              appStore.activeTab === item.key
                ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-semibold'
                : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] font-medium'
            "
            @click="appStore.activeTab = item.key"
          >
            <AppIcon :name="item.icon" :size="17" />
            <span class="flex-1 text-left truncate">{{ item.label }}</span>
            <span
              v-if="item.key === 'proxy' && appStore.proxyRunning"
              class="w-2 h-2 rounded-full bg-[var(--success)] shrink-0 shadow-[0_0_0_2px_var(--bg-sidebar)]"
            />
          </button>
        </div>
      </div>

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
          <AppIcon name="storage" :size="16" />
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
            <AppIcon name="settings" :size="16" />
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
            :title="t('common.minimize')"
            class="w-10 h-full flex items-center justify-center text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] transition-colors cursor-pointer"
            @click="minimizeWindow"
          >
            <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.3">
              <line x1="2" y1="6" x2="10" y2="6" />
            </svg>
          </button>
          <button
            type="button"
            :title="isMaximized ? t('common.restoreWindow') : t('common.maximize')"
            class="w-10 h-full flex items-center justify-center text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] transition-colors cursor-pointer"
            @click="toggleMaximizeWindow"
          >
            <svg
              v-if="isMaximized"
              width="11"
              height="11"
              viewBox="0 0 12 12"
              fill="none"
              stroke="currentColor"
              stroke-width="1.2"
            >
              <rect x="2" y="3.5" width="6.5" height="6.5" rx="0.8" />
              <path d="M3.8 3.5V2.3c0-.4.3-.8.8-.8h5.1c.4 0 .8.3.8.8v5.1c0 .4-.3.8-.8.8H8.5" />
            </svg>
            <svg
              v-else
              width="11"
              height="11"
              viewBox="0 0 12 12"
              fill="none"
              stroke="currentColor"
              stroke-width="1.2"
            >
              <rect x="2" y="2" width="8" height="8" rx="1" />
            </svg>
          </button>
          <button
            type="button"
            :title="t('common.close')"
            class="w-11 h-full flex items-center justify-center text-[var(--text-secondary)] hover:bg-[var(--danger)] hover:text-white transition-colors cursor-pointer"
            @click="closeWindow"
          >
            <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.35">
              <line x1="2.5" y1="2.5" x2="9.5" y2="9.5" />
              <line x1="9.5" y1="2.5" x2="2.5" y2="9.5" />
            </svg>
          </button>
        </div>
      </div>

      <main class="flex-1 px-6 pt-1 pb-5 min-w-0 min-h-0 overflow-hidden bg-[var(--bg-base)]">
        <ClipboardView
          v-if="appStore.activeTab === 'clipboard'"
          @preview="previewMedia = $event"
          @create-reminder-from-text="createReminderFromText"
          @scan-qr="handleScanQr"
        />
        <NotesView
          v-else-if="appStore.activeTab === 'notes'"
          @preview="previewMedia = $event"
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
          @ocr="handleLightboxOcr"
        />
        <QrCodeView v-else-if="appStore.activeTab === 'qrcode'" />
        <ProxyView
          v-else-if="appStore.activeTab === 'proxy' && appStore.settings.modules.proxy"
          @preview="previewMedia = $event"
        />
        <StorageView v-else-if="appStore.activeTab === 'storage'" />
        <SettingsView v-else-if="appStore.activeTab === 'settings'" />
      </main>
    </div>

    <!-- Lightweight media lightbox -->
    <MediaLightbox
      :media="previewMedia"
      @close="previewMedia = null"
      @ocr="handleLightboxOcr"
      @pin="handleLightboxPin"
      @open-external="handleLightboxReveal"
    />

    <!-- OCR / QR quick result modal -->
    <AppModal
      :open="Boolean(ocrResultText)"
      :title="extractResultMode === 'qr' ? t('main.qrModalTitle') : t('main.ocrModalTitle')"
      @close="ocrResultText = ''"
    >
      <textarea
        v-model="ocrResultText"
        rows="8"
        class="w-full p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[14px] leading-relaxed selectable outline-none"
      />
      <template #footer>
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
