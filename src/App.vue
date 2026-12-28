<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted } from "vue";
import { api, safeListen } from "@/api/tauri";
import { setLocale } from "@/i18n";
import type { AppSettings, ThemeMode } from "@/types/models";
import AppToast from "@/components/ui/AppToast.vue";
import MainWindow from "@/windows/MainWindow.vue";
import CaptureOverlay from "@/windows/CaptureOverlay.vue";
import PinWindow from "@/windows/PinWindow.vue";
import RecorderBar from "@/windows/RecorderBar.vue";
import RegionFrameWindow from "@/windows/RegionFrameWindow.vue";
import MediaEditorWindow from "@/windows/MediaEditorWindow.vue";
import ReminderAlertWindow from "@/windows/ReminderAlertWindow.vue";
import ClipboardUrlPopup from "@/windows/ClipboardUrlPopup.vue";
import ProxyLanPopup from "@/windows/ProxyLanPopup.vue";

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
  const isThemedAux = ["recorder-bar", "editor", "reminder-alert", "clipboard-url-popup", "proxy-lan-popup"].includes(windowType.value);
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
    try {
      const s = await api.getSettings();
      setLocale(s.language);
      if (isThemedAux) applyGlobalTheme(s.theme);
    } catch {
      // default system / zh
    } finally {
      if (isThemedAux) {
        delete document.documentElement.dataset.themePending;
      }
    }
    unlistenTheme = await safeListen<AppSettings>("settings-changed", (updated) => {
      setLocale(updated.language);
      if (isThemedAux) applyGlobalTheme(updated.theme);
    });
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
  <RegionFrameWindow v-else-if="windowType === 'region-frame'" />
  <MediaEditorWindow v-else-if="windowType === 'editor'" :session-id="sessionId" />
  <ReminderAlertWindow
    v-else-if="windowType === 'reminder-alert'"
    :reminder-id="reminderId"
    :title="reminderTitle"
    :description="reminderDesc"
  />
  <ClipboardUrlPopup v-else-if="windowType === 'clipboard-url-popup'" />
  <ProxyLanPopup v-else-if="windowType === 'proxy-lan-popup'" />
  <MainWindow v-else />

  <AppToast />
</template>
