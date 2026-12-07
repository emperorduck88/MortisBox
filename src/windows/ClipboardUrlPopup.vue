<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, safeListen } from "@/api/tauri";
import { useI18n } from "@/i18n";
import type { ClipboardUrlPopupState } from "@/types/models";
import AppIcon from "@/components/ui/AppIcon.vue";

const { t } = useI18n();

const url = ref("");
const hotkey = ref("");
const durationMs = ref(3000);
const remainingMs = ref(3000);
const hovering = ref(false);
const opening = ref(false);
const presented = ref(false);

let rafId: number | null = null;
let lastTick = 0;
let unlistenUpdate: (() => void) | null = null;
let closed = false;

const displayHost = computed(() => {
  if (!url.value) return "";
  try {
    const parsed = new URL(url.value);
    return parsed.host.replace(/^www\./i, "");
  } catch {
    return url.value.replace(/^https?:\/\//i, "").split("/")[0] || url.value;
  }
});

const displayUrl = computed(() => {
  if (!url.value) return "";
  return url.value.replace(/^https?:\/\//i, "");
});

const progressPercent = computed(() => {
  if (durationMs.value <= 0) return 0;
  return Math.max(0, Math.min(100, (remainingMs.value / durationMs.value) * 100));
});

function stopTimer() {
  if (rafId !== null) {
    cancelAnimationFrame(rafId);
    rafId = null;
  }
}

function tick(now: number) {
  if (closed) {
    stopTimer();
    return;
  }
  if (!hovering.value) {
    const dt = now - lastTick;
    remainingMs.value = Math.max(0, remainingMs.value - dt);
    if (remainingMs.value <= 0) {
      stopTimer();
      void dismiss();
      return;
    }
  }
  lastTick = now;
  rafId = requestAnimationFrame(tick);
}

function startCountdown(ms: number) {
  stopTimer();
  durationMs.value = Math.max(500, ms || 3000);
  remainingMs.value = durationMs.value;
  lastTick = performance.now();
  rafId = requestAnimationFrame(tick);
}

function waitForPaintedFrames(count: number, maxWaitMs: number): Promise<void> {
  return new Promise((resolve) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(finish, maxWaitMs);
    const step = (remaining: number) => {
      if (settled) return;
      if (remaining <= 0) {
        finish();
        return;
      }
      requestAnimationFrame(() => step(remaining - 1));
    };
    step(count);
  });
}

async function applyPayload(payload: ClipboardUrlPopupState) {
  // The window may be reused for a new URL: reset interactive state.
  closed = false;
  opening.value = false;
  url.value = payload.url;
  hotkey.value = payload.hotkey;
  durationMs.value = Math.max(500, payload.durationMs || 3000);
  remainingMs.value = durationMs.value;
  if (!presented.value) {
    presented.value = true;
    await nextTick();
    // Let WebView2 rasterize & commit the painted card before uncloaking the native window.
    await waitForPaintedFrames(2, 120);
    if (closed) return;
    try {
      await api.presentClipboardUrlPopup();
    } catch {
      // ignore
    }
  } else {
    await nextTick();
  }
  if (!closed) {
    startCountdown(payload.durationMs || 3000);
  }
}

async function dismiss() {
  if (closed) return;
  closed = true;
  stopTimer();
  try {
    await api.dismissClipboardUrlPopup();
  } catch {
    try {
      await getCurrentWindow().destroy();
    } catch {
      closed = false;
      opening.value = false;
    }
  }
}

// Same backend flow as the global hotkey: close popup, then open the browser.
async function openUrl() {
  if (!url.value || opening.value) return;
  opening.value = true;
  closed = true;
  stopTimer();
  try {
    await api.openClipboardPopupUrl(url.value);
  } catch {
    closed = false;
    opening.value = false;
    await dismiss();
  }
}

function onKeyDown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    void dismiss();
  } else if (e.key === "Enter") {
    void openUrl();
  }
}

onMounted(async () => {
  window.addEventListener("keydown", onKeyDown);
  unlistenUpdate = await safeListen<ClipboardUrlPopupState>(
    "clipboard-url-popup-update",
    (payload) => {
      if (payload?.url) {
        void applyPayload(payload);
      }
    }
  );
  try {
    const state = await api.getClipboardUrlPopupState();
    if (state?.url) {
      await applyPayload(state);
    } else {
      await dismiss();
    }
  } catch {
    await dismiss();
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown);
  stopTimer();
  unlistenUpdate?.();
});
</script>

<template>
  <div class="w-full h-full p-[12px] pointer-events-none">
    <div
      v-if="url"
      :class="[
        presented ? 'url-popup-enter' : 'opacity-0',
        'pointer-events-auto relative w-full h-full rounded-[18px] bg-[var(--bg-surface)] border border-[var(--border-strong)] hover:border-[var(--accent)]/60 shadow-[0_6px_18px_rgba(0,0,0,0.16)] flex flex-col overflow-hidden cursor-pointer select-none transition-colors duration-150',
      ]"
      @click="openUrl"
      @mouseenter="hovering = true"
      @mouseleave="hovering = false"
    >
    <!-- Header row -->
    <div class="flex items-center justify-between gap-2 px-3.5 pt-2.5 pb-0.5 shrink-0">
      <div class="flex items-center gap-2 min-w-0">
        <span
          class="w-6 h-6 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0"
        >
          <AppIcon name="globe" :size="13.5" />
        </span>
        <span class="text-[12px] font-semibold tracking-tight text-[var(--text-secondary)] truncate">
          {{ t("urlPopup.header") }}
        </span>
      </div>

      <div class="flex items-center gap-1.5 shrink-0">
        <span
          v-if="hotkey"
          class="px-1.5 py-0.5 rounded-md text-[10.5px] font-mono leading-none bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-muted)]"
        >
          {{ hotkey }}
        </span>
        <button
          type="button"
          :title="t('common.close')"
          class="w-6 h-6 rounded-full flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors cursor-pointer"
          @click.stop="dismiss"
        >
          <AppIcon name="close" :size="13" />
        </button>
      </div>
    </div>

    <!-- URL & Open Action -->
    <div class="flex-1 flex items-center justify-between gap-3 px-3.5 pt-0.5 pb-3 min-h-0">
      <div class="min-w-0 flex-1">
        <div class="text-[16px] font-semibold text-[var(--text-primary)] truncate leading-snug">
          {{ displayHost }}
        </div>
        <div
          class="text-[12px] text-[var(--text-muted)] leading-[1.35] mt-0.5 line-clamp-2 break-all"
          :title="url"
        >
          {{ displayUrl }}
        </div>
      </div>

      <button
        type="button"
        class="shrink-0 self-center inline-flex items-center justify-center gap-1.5 px-4 py-2 rounded-full text-[13px] font-semibold bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white transition-colors cursor-pointer"
        @click.stop="openUrl"
      >
        <span>{{ t("urlPopup.open") }}</span>
        <AppIcon name="external-link" :size="13.5" />
      </button>
    </div>

    <!-- Auto-dismiss progress bar -->
    <div class="absolute left-0 right-0 bottom-0 h-[3px] bg-[var(--border-subtle)]/50">
      <div
        class="h-full bg-[var(--accent)]/85 rounded-r-full"
        :style="{ width: `${progressPercent}%` }"
      />
    </div>
    </div>
  </div>
</template>

<style scoped>
.url-popup-enter {
  animation: urlPopupIn 140ms cubic-bezier(0.22, 1, 0.36, 1) both;
}

@keyframes urlPopupIn {
  from {
    opacity: 0.96;
    transform: translateY(4px) scale(0.99);
  }
  to {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
}
</style>
