<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, onMounted, ref } from "vue";
import { api, safeListen } from "@/api/tauri";
import { setLocale } from "@/i18n";
import type { AppSettings, ThemeMode } from "@/types/models";
import AppToast from "@/components/ui/AppToast.vue";
import CaptureOverlay from "@/windows/CaptureOverlay.vue";

// Keep the capture overlay synchronous for the hotkey's first-paint latency.
// Auxiliary windows and the main shell only load when this entry is used for them.
const MainWindow = defineAsyncComponent(() => import("@/windows/MainWindow.vue"));
const PinWindow = defineAsyncComponent(() => import("@/windows/PinWindow.vue"));
const RecorderBar = defineAsyncComponent(() => import("@/windows/RecorderBar.vue"));
const ScrollCaptureBar = defineAsyncComponent(() => import("@/windows/ScrollCaptureBar.vue"));
const RegionFrameWindow = defineAsyncComponent(() => import("@/windows/RegionFrameWindow.vue"));
const MediaEditorWindow = defineAsyncComponent(() => import("@/windows/MediaEditorWindow.vue"));
const ReminderAlertWindow = defineAsyncComponent(() => import("@/windows/ReminderAlertWindow.vue"));
const ClipboardUrlPopup = defineAsyncComponent(() => import("@/windows/ClipboardUrlPopup.vue"));
const ClipboardHistoryPopup = defineAsyncComponent(() => import("@/windows/ClipboardHistoryPopup.vue"));
const ProxyLanPopup = defineAsyncComponent(() => import("@/windows/ProxyLanPopup.vue"));

const params = new URLSearchParams(window.location.search);
const windowType = computed(() => params.get("window") || "main");
const sessionId = computed(() => params.get("sessionId") || "");
const relPath = computed(() => params.get("relPath") || "");
const textKey = computed(() => params.get("textKey") || "");
const recMode = computed<"screen" | "audio">(() =>
  params.get("mode") === "audio" ? "audio" : "screen"
);
const reminderId = computed(() => params.get("reminderId") || "");
const reminderTitle = computed(() => params.get("title") || "");
const reminderDesc = computed(() => params.get("description") || "");
const clipboardHotkey = ref("");

let unlistenTheme: (() => void) | null = null;
let currentThemeMode: ThemeMode = "system";
let colorSchemeMq: MediaQueryList | null = null;

function applyGlobalTheme(mode: ThemeMode) {
  currentThemeMode = mode;
  const root = document.documentElement;
  if (mode === "system") {
    const prefersLight = window.matchMedia("(prefers-color-scheme: light)").matches;
    root.dataset.theme = prefersLight ? "light" : "dark";
  } else {
    root.dataset.theme = mode;
  }
}

function onSystemColorSchemeChange() {
  if (currentThemeMode === "system") {
    applyGlobalTheme("system");
  }
}

function blockBrowserShortcuts(e: KeyboardEvent) {
  const key = e.key;
  const lower = key.toLowerCase();
  const isMod = e.ctrlKey || e.metaKey;
  const target = e.target as HTMLElement | null;
  const inEditable = Boolean(target?.isContentEditable);

  // Allow Ctrl+U (underline) inside rich note editor
  if (inEditable && isMod && !e.shiftKey && lower === "u") {
    return;
  }

  // Block browser-only shortcuts (Find bar, DevTools, Reload, Print, View Source, History nav)
  // Do NOT call stopPropagation so custom hotkey inputs can still capture F3 / F5 / F12 normally.
  if (
    key === "F3" ||
    key === "F5" ||
    key === "F7" ||
    key === "F12" ||
    (isMod && ["f", "g", "r", "p", "u", "j", "h"].includes(lower)) ||
    (isMod && e.shiftKey && ["i", "j", "c", "r"].includes(lower)) ||
    (e.altKey && (key === "ArrowLeft" || key === "ArrowRight"))
  ) {
    e.preventDefault();
  }
}

function blockDefaultContextMenu(e: MouseEvent) {
  if (e.defaultPrevented) return;
  const target = e.target as HTMLElement | null;
  const tag = target?.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || target?.isContentEditable) {
    return;
  }
  const selection = window.getSelection?.()?.toString();
  if (selection && selection.length > 0) {
    return;
  }
  e.preventDefault();
}

onMounted(async () => {
  window.addEventListener("keydown", blockBrowserShortcuts, { capture: true });
  window.addEventListener("contextmenu", blockDefaultContextMenu);
  // Keep auxiliary windows synced with language (and Dark B / Light D theme where applicable)
  const isThemedAux = ["scroll-capture", "recorder-bar", "editor", "reminder-alert", "clipboard-url-popup", "clipboard-history-popup", "proxy-lan-popup"].includes(windowType.value);
  const needsAuxSettings = isThemedAux || ["capture", "pin"].includes(windowType.value);
  if (needsAuxSettings) {
    if (isThemedAux) {
      // Keep auxiliary windows hidden until their persisted theme is applied.
      // This prevents a brief warm-light flash before a custom theme such as mint loads.
      document.documentElement.dataset.themePending = "1";
      if (window.matchMedia) {
        colorSchemeMq = window.matchMedia("(prefers-color-scheme: light)");
        colorSchemeMq.addEventListener("change", onSystemColorSchemeChange);
      }
    }
    function applySettings(s: AppSettings) {
      setLocale(s.language);
      if (isThemedAux) applyGlobalTheme(s.theme);
      if (windowType.value === "clipboard-history-popup") {
        clipboardHotkey.value = s.modules.clipboard && !s.hotkeys.paused ? s.hotkeys.openClipboard.trim() : "";
      }
    }
    try {
      applySettings(await api.getSettings());
    } catch {
      // default system / zh
    } finally {
      if (isThemedAux) {
        delete document.documentElement.dataset.themePending;
      }
    }
    unlistenTheme = await safeListen<AppSettings>("settings-changed", applySettings);
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", blockBrowserShortcuts, { capture: true });
  window.removeEventListener("contextmenu", blockDefaultContextMenu);
  colorSchemeMq?.removeEventListener("change", onSystemColorSchemeChange);
  unlistenTheme?.();
});
</script>

<template>
  <CaptureOverlay v-if="windowType === 'capture'" :session-id="sessionId" />
  <PinWindow v-else-if="windowType === 'pin'" :rel-path="relPath" :text-key="textKey" />
  <RecorderBar v-else-if="windowType === 'recorder-bar'" :initial-mode="recMode" />
  <ScrollCaptureBar v-else-if="windowType === 'scroll-capture'" />
  <RegionFrameWindow v-else-if="windowType === 'region-frame'" />
  <MediaEditorWindow v-else-if="windowType === 'editor'" :session-id="sessionId" />
  <ReminderAlertWindow
    v-else-if="windowType === 'reminder-alert'"
    :reminder-id="reminderId"
    :title="reminderTitle"
    :description="reminderDesc"
  />
  <ClipboardUrlPopup v-else-if="windowType === 'clipboard-url-popup'" />
  <ClipboardHistoryPopup v-else-if="windowType === 'clipboard-history-popup'" :open-hotkey="clipboardHotkey" />
  <ProxyLanPopup v-else-if="windowType === 'proxy-lan-popup'" />
  <MainWindow v-else />

  <AppToast />
</template>
