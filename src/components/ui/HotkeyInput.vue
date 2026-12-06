<script lang="ts">
import { api } from "@/api/tauri";

// Coordinate global hotkey suspension across all HotkeyInput instances so
// switching directly between inputs or clicking outside never races IPC calls.
let activeStopper: ((restoreHotkeys: boolean, immediate?: boolean) => void) | null = null;
let backendSuspended = false;
let resumeTimer: ReturnType<typeof setTimeout> | null = null;
let suspendQueue: Promise<void> = Promise.resolve();

function enqueueHotkeysSuspended(suspended: boolean) {
  suspendQueue = suspendQueue
    .then(() => api.setHotkeysSuspended(suspended))
    .catch(() => {});
}

function suspendGlobalHotkeys() {
  if (resumeTimer !== null) {
    clearTimeout(resumeTimer);
    resumeTimer = null;
  }
  if (!backendSuspended) {
    backendSuspended = true;
    enqueueHotkeysSuspended(true);
  }
}

function resumeGlobalHotkeys(immediate = false) {
  if (resumeTimer !== null) {
    clearTimeout(resumeTimer);
    resumeTimer = null;
  }
  if (!backendSuspended) return;

  const runResume = () => {
    resumeTimer = null;
    if (activeStopper === null && backendSuspended) {
      backendSuspended = false;
      enqueueHotkeysSuspended(false);
    }
  };

  if (immediate) {
    runResume();
  } else {
    resumeTimer = setTimeout(runResume, 60);
  }
}

function markHotkeysSyncedBySave() {
  if (resumeTimer !== null) {
    clearTimeout(resumeTimer);
    resumeTimer = null;
  }
  backendSuspended = false;
}
</script>

<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { useI18n } from "@/i18n";
import AppIcon from "./AppIcon.vue";

const modelValue = defineModel<string>({ required: true });
const props = defineProps<{ placeholder?: string }>();
const { t } = useI18n();
const recording = ref(false);
const heldPreview = ref("");
const buttonRef = ref<HTMLButtonElement | null>(null);

const isMac =
  typeof navigator !== "undefined" &&
  /mac/i.test(navigator.platform || navigator.userAgent);

const CODE_KEY_MAP: Record<string, string> = {
  Space: "Space",
  Tab: "Tab",
  Enter: "Enter",
  Backspace: "Backspace",
  Delete: "Delete",
  Minus: "Minus",
  Equal: "Equal",
  BracketLeft: "BracketLeft",
  BracketRight: "BracketRight",
  Backslash: "Backslash",
  Semicolon: "Semicolon",
  Quote: "Quote",
  Backquote: "Backquote",
  Comma: "Comma",
  Period: "Period",
  Slash: "Slash",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "ArrowUp",
  ArrowDown: "ArrowDown",
  ArrowLeft: "ArrowLeft",
  ArrowRight: "ArrowRight",
  PrintScreen: "PrintScreen",
  Pause: "Pause",
  ScrollLock: "ScrollLock",
  NumpadAdd: "NumpadAdd",
  NumpadSubtract: "NumpadSubtract",
  NumpadMultiply: "NumpadMultiply",
  NumpadDivide: "NumpadDivide",
  NumpadDecimal: "NumpadDecimal",
  NumpadEnter: "NumpadEnter",
  NumpadEqual: "NumpadEqual",
};

const KEY_FALLBACK_MAP: Record<string, string> = {
  " ": "Space",
  Spacebar: "Space",
  Tab: "Tab",
  Enter: "Enter",
  Backspace: "Backspace",
  Delete: "Delete",
  "-": "Minus",
  "=": "Equal",
  "[": "BracketLeft",
  "]": "BracketRight",
  "\\": "Backslash",
  ";": "Semicolon",
  "'": "Quote",
  "`": "Backquote",
  ",": "Comma",
  ".": "Period",
  "/": "Slash",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "ArrowUp",
  ArrowDown: "ArrowDown",
  ArrowLeft: "ArrowLeft",
  ArrowRight: "ArrowRight",
  PrintScreen: "PrintScreen",
  Pause: "Pause",
  ScrollLock: "ScrollLock",
};

const IGNORE_ONLY_MODIFIER_CODES = new Set([
  "ControlLeft",
  "ControlRight",
  "ShiftLeft",
  "ShiftRight",
  "AltLeft",
  "AltRight",
  "MetaLeft",
  "MetaRight",
  "OSLeft",
  "OSRight",
  "CapsLock",
  "NumLock",
  "Fn",
  "FnLock",
]);

const IGNORE_ONLY_MODIFIER_KEYS = new Set([
  "Control",
  "Shift",
  "Alt",
  "AltGraph",
  "Meta",
  "OS",
  "Super",
  "CapsLock",
  "NumLock",
  "Fn",
  "FnLock",
]);

function getModifierParts(e: KeyboardEvent): string[] {
  const parts: string[] = [];
  if (isMac) {
    if (e.metaKey) parts.push("Cmd");
    if (e.ctrlKey) parts.push("Ctrl");
    if (e.altKey) parts.push("Alt");
    if (e.shiftKey) parts.push("Shift");
  } else {
    if (e.ctrlKey) parts.push("Ctrl");
    if (e.altKey) parts.push("Alt");
    if (e.shiftKey) parts.push("Shift");
    if (e.metaKey) parts.push("Super");
  }
  return parts;
}

function normalizeKey(e: KeyboardEvent): string | null {
  const code = e.code || "";
  if (IGNORE_ONLY_MODIFIER_CODES.has(code) || IGNORE_ONLY_MODIFIER_KEYS.has(e.key)) {
    return null;
  }

  const parts = getModifierParts(e);

  let mainKey = "";
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) {
    mainKey = code;
  } else if (/^Key[A-Z]$/.test(code)) {
    mainKey = code.slice(3);
  } else if (/^Digit[0-9]$/.test(code)) {
    mainKey = code.slice(5);
  } else if (/^Numpad[0-9]$/.test(code)) {
    mainKey = code;
  } else if (CODE_KEY_MAP[code]) {
    mainKey = CODE_KEY_MAP[code];
  } else if (/^F([1-9]|1[0-9]|2[0-4])$/i.test(e.key)) {
    mainKey = e.key.toUpperCase();
  } else if (/^[a-zA-Z]$/.test(e.key)) {
    mainKey = e.key.toUpperCase();
  } else if (/^[0-9]$/.test(e.key)) {
    mainKey = e.key;
  } else if (KEY_FALLBACK_MAP[e.key]) {
    mainKey = KEY_FALLBACK_MAP[e.key];
  } else {
    return null;
  }

  // Require at least one modifier for non-function single keys so typing doesn't get hijacked
  const isFunctionKey = /^F([1-9]|1[0-9]|2[0-4])$/.test(mainKey) || mainKey === "PrintScreen";
  if (parts.length === 0 && !isFunctionKey) {
    return null;
  }

  parts.push(mainKey);
  return parts.join("+");
}

function attachWindowListeners() {
  // Use window-level capture listeners because macOS WKWebView (WebKit/Safari)
  // does NOT give keyboard focus to <button> elements when clicked with a mouse.
  window.addEventListener("keydown", onWindowKeyDown, { capture: true });
  window.addEventListener("keyup", onWindowKeyUp, { capture: true });
  window.addEventListener("pointerdown", onWindowPointerDown, { capture: true });
  window.addEventListener("mousedown", onWindowPointerDown, { capture: true });
  window.addEventListener("blur", onWindowBlur);
}

function detachWindowListeners() {
  window.removeEventListener("keydown", onWindowKeyDown, { capture: true });
  window.removeEventListener("keyup", onWindowKeyUp, { capture: true });
  window.removeEventListener("pointerdown", onWindowPointerDown, { capture: true });
  window.removeEventListener("mousedown", onWindowPointerDown, { capture: true });
  window.removeEventListener("blur", onWindowBlur);
}

function stopRecording(restoreHotkeys: boolean, immediate = false) {
  if (!recording.value) return;
  recording.value = false;
  heldPreview.value = "";
  detachWindowListeners();
  if (activeStopper === stopRecording) {
    activeStopper = null;
  }
  if (restoreHotkeys) {
    resumeGlobalHotkeys(immediate);
  }
}

function beginRecording() {
  // Ensure any previously focused <input> (e.g. blacklist box) loses focus on macOS WKWebView
  const activeEl = document.activeElement as HTMLElement | null;
  if (activeEl && activeEl !== buttonRef.value) {
    activeEl.blur();
  }
  window.focus();
  buttonRef.value?.focus();

  if (recording.value) return;

  // Cancel any other HotkeyInput that was recording without unsuspending hotkeys in between
  if (activeStopper && activeStopper !== stopRecording) {
    activeStopper(false);
  }

  recording.value = true;
  heldPreview.value = "";
  activeStopper = stopRecording;
  attachWindowListeners();

  // Temporarily suspend active global hotkeys so pressing existing combos (e.g. F1) can be captured here
  suspendGlobalHotkeys();
}

function onWindowPointerDown(e: Event) {
  if (!recording.value) return;
  const target = e.target as Node | null;
  if (target && buttonRef.value?.contains(target)) {
    return;
  }
  stopRecording(true, false);
}

function onWindowBlur() {
  stopRecording(true, true);
}

function onWindowKeyUp(e: KeyboardEvent) {
  if (!recording.value) return;
  const mods = getModifierParts(e);
  heldPreview.value = mods.length > 0 ? `${mods.join("+")}+...` : "";
}

function onWindowKeyDown(e: KeyboardEvent) {
  if (!recording.value) return;
  e.preventDefault();
  e.stopPropagation();
  e.stopImmediatePropagation();

  if (e.code === "Escape" || e.key === "Escape") {
    stopRecording(true, true);
    return;
  }

  const hasModifiers = e.ctrlKey || e.altKey || e.shiftKey || e.metaKey;
  if (!hasModifiers && (e.code === "Backspace" || e.code === "Delete" || e.key === "Backspace" || e.key === "Delete")) {
    if (modelValue.value === "") {
      stopRecording(true, true);
    } else {
      stopRecording(false);
      markHotkeysSyncedBySave();
      modelValue.value = "";
    }
    return;
  }

  const combo = normalizeKey(e);
  if (combo) {
    if (modelValue.value === combo) {
      // Unchanged combo won't trigger @update:model-value, so restore shortcuts directly
      stopRecording(true, true);
    } else {
      stopRecording(false);
      markHotkeysSyncedBySave();
      modelValue.value = combo;
    }
    return;
  }

  // Show live modifier feedback (e.g. "Cmd+Shift+...") while the user holds modifier keys
  const mods = getModifierParts(e);
  heldPreview.value = mods.length > 0 ? `${mods.join("+")}+...` : "";
}

function clearHotkey() {
  if (recording.value) {
    stopRecording(false);
  }
  if (modelValue.value !== "") {
    markHotkeysSyncedBySave();
    modelValue.value = "";
  } else {
    resumeGlobalHotkeys(true);
  }
}

onBeforeUnmount(() => {
  if (recording.value) {
    stopRecording(true, true);
  }
});
</script>

<template>
  <div class="inline-flex items-center gap-1">
    <button
      ref="buttonRef"
      type="button"
      class="min-w-[144px] h-8 px-3 rounded-[9px] text-[13px] font-mono border text-left transition-colors cursor-pointer"
      :class="
        recording
          ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]'
          : 'border-[var(--border-subtle)] bg-[var(--bg-elevated)] text-[var(--text-primary)] hover:border-[var(--border-strong)]'
      "
      @click="beginRecording"
    >
      <span
        v-if="recording"
        :class="heldPreview ? 'font-mono text-[13px]' : 'font-sans text-[12.5px]'"
      >
        {{ heldPreview || t("hotkey.pressPrompt") }}
      </span>
      <span v-else-if="modelValue">{{ modelValue }}</span>
      <span v-else class="text-[var(--text-muted)] font-sans text-[12.5px]">
        {{ props.placeholder || t("hotkey.unset") }}
      </span>
    </button>
    <button
      v-if="modelValue"
      type="button"
      :title="t('hotkey.clearTitle')"
      class="p-1 rounded hover:bg-[var(--bg-hover)] text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
      @click="clearHotkey"
    >
      <AppIcon name="close" :size="13" />
    </button>
  </div>
</template>
