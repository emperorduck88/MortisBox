<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { api } from "@/api/tauri";
import { useI18n } from "@/i18n";
import AppIcon from "./AppIcon.vue";

const modelValue = defineModel<string>({ required: true });
const props = defineProps<{ placeholder?: string }>();
const { t } = useI18n();
const recording = ref(false);

const CODE_KEY_MAP: Record<string, string> = {
  Space: "Space",
  Tab: "Tab",
  Enter: "Enter",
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
};

const IGNORE_ONLY_MODIFIERS = new Set([
  "ControlLeft",
  "ControlRight",
  "ShiftLeft",
  "ShiftRight",
  "AltLeft",
  "AltRight",
  "MetaLeft",
  "MetaRight",
]);

function normalizeKey(e: KeyboardEvent): string | null {
  const code = e.code;
  if (IGNORE_ONLY_MODIFIERS.has(code)) return null;

  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Super");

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
  } else if (/^F([1-9]|1[0-2])$/i.test(e.key)) {
    mainKey = e.key.toUpperCase();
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

function beginRecording() {
  if (recording.value) return;
  recording.value = true;
  // Temporarily suspend active global hotkeys so pressing existing combos (e.g. F1) can be captured here
  void api.setHotkeysSuspended(true).catch(() => {});
}

function cancelRecording() {
  if (!recording.value) return;
  recording.value = false;
  void api.setHotkeysSuspended(false).catch(() => {});
}

function onKeyDown(e: KeyboardEvent) {
  if (!recording.value) return;
  e.preventDefault();
  e.stopPropagation();

  if (e.code === "Escape" || e.key === "Escape") {
    cancelRecording();
    return;
  }
  if (e.code === "Backspace" || e.code === "Delete") {
    recording.value = false;
    if (modelValue.value === "") {
      void api.setHotkeysSuspended(false).catch(() => {});
    } else {
      modelValue.value = "";
    }
    return;
  }
  const combo = normalizeKey(e);
  if (combo) {
    recording.value = false;
    if (modelValue.value === combo) {
      // Unchanged combo won't trigger @update:model-value, so restore shortcuts directly
      void api.setHotkeysSuspended(false).catch(() => {});
    } else {
      modelValue.value = combo;
    }
  }
}

onBeforeUnmount(() => {
  if (recording.value) {
    void api.setHotkeysSuspended(false).catch(() => {});
  }
});
</script>

<template>
  <div class="inline-flex items-center gap-1">
    <button
      type="button"
      class="min-w-[144px] h-8 px-3 rounded-[9px] text-[13px] font-mono border text-left transition-colors cursor-pointer"
      :class="
        recording
          ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]'
          : 'border-[var(--border-subtle)] bg-[var(--bg-elevated)] text-[var(--text-primary)] hover:border-[var(--border-strong)]'
      "
      @click="beginRecording"
      @blur="cancelRecording"
      @keydown="onKeyDown"
    >
      <span v-if="recording" class="font-sans text-[12.5px]">{{ t("hotkey.pressPrompt") }}</span>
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
      @click="modelValue = ''"
    >
      <AppIcon name="close" :size="13" />
    </button>
  </div>
</template>
