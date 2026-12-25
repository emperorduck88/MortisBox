<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, safeListen } from "@/api/tauri";
import { useI18n } from "@/i18n";
import type { ProxyLanDeviceInfo, ProxyLanPopupState } from "@/types/models";
import AppIcon from "@/components/ui/AppIcon.vue";

const { t } = useI18n();

const devices = ref<ProxyLanDeviceInfo[]>([]);
const presented = ref(false);
const acting = ref(false);

let unlistenUpdate: (() => void) | null = null;
let closed = false;

const isMulti = computed(() => devices.value.length > 1);
const primaryDevice = computed(() => devices.value[0] || null);

const headerLabel = computed(() =>
  isMulti.value
    ? t("lanPopup.headerMulti", { count: devices.value.length })
    : t("lanPopup.headerSingle")
);

const titleText = computed(() => {
  const first = primaryDevice.value;
  if (!first) return "";
  return isMulti.value
    ? t("lanPopup.multiTitle", { ip: first.ip, count: devices.value.length })
    : `lan-${first.ip}`;
});

const sourcePillText = computed(() => {
  const first = primaryDevice.value;
  if (!first) return "";
  if (first.source === "cert_portal") return t("lanPopup.sourceCert");
  if (first.source === "client_hints") return t("lanPopup.sourceCh");
  if (first.source === "ua") return t("lanPopup.sourceUa");
  return t("lanPopup.sourceConnect");
});

const onlyBtnLabel = computed(() =>
  isMulti.value
    ? t("lanPopup.onlyMulti", { count: devices.value.length })
    : t("lanPopup.onlySingle")
);

function deviceBadgeText(d: ProxyLanDeviceInfo): string {
  return d.deviceLabel?.trim() || t("lanPopup.unknownDevice");
}

function deviceMetaLine(d: ProxyLanDeviceInfo): string {
  if (d.lastTarget) return d.lastTarget;
  return t("lanPopup.waitingTarget");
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

async function applyPayload(payload: ProxyLanPopupState) {
  closed = false;
  acting.value = false;
  devices.value = Array.isArray(payload.devices) ? payload.devices : [];
  if (!presented.value) {
    presented.value = true;
    await nextTick();
    // Let WebView2 rasterize & commit the painted card before uncloaking native window.
    await waitForPaintedFrames(2, 120);
    if (closed) return;
    try {
      await api.proxyPresentLanPopup();
    } catch {
      // ignore
    }
  }
}

async function dismiss() {
  if (closed) return;
  closed = true;
  try {
    await api.proxyDismissLanPopup();
  } catch {
    try {
      await getCurrentWindow().destroy();
    } catch {
      closed = false;
      acting.value = false;
    }
  }
}

async function handleOnlyDevices() {
  if (acting.value || devices.value.length === 0) return;
  acting.value = true;
  closed = true;
  try {
    await api.proxyLanPopupOnlyDevices(devices.value.map((d) => d.ip));
  } catch {
    closed = false;
    acting.value = false;
  }
}

async function handleGoSettings() {
  if (acting.value || devices.value.length === 0) return;
  acting.value = true;
  closed = true;
  try {
    await api.proxyLanPopupOpenFilters(devices.value.map((d) => d.ip));
  } catch {
    closed = false;
    acting.value = false;
  }
}

function onKeyDown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    void dismiss();
  }
}

onMounted(async () => {
  window.addEventListener("keydown", onKeyDown);
  unlistenUpdate = await safeListen<ProxyLanPopupState>(
    "proxy-lan-popup-update",
    (payload) => {
      if (payload?.devices?.length) {
        void applyPayload(payload);
      }
    }
  );
  try {
    const state = await api.proxyGetLanPopupState();
    if (state?.devices?.length) {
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
  unlistenUpdate?.();
});
</script>

<template>
  <div class="w-full h-full pointer-events-none">
    <div
      v-if="primaryDevice"
      :class="[
        presented ? 'lan-popup-enter' : 'opacity-0',
        'pointer-events-auto relative w-full h-full rounded-[18px] bg-[var(--bg-surface)] border border-[var(--border-strong)] flex flex-col justify-between overflow-hidden select-none',
      ]"
    >
      <!-- Header row -->
      <div class="flex items-center justify-between gap-2 px-3.5 pt-2.5 pb-1 shrink-0">
        <div class="flex items-center gap-2 min-w-0">
          <span
            class="w-6.5 h-6.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0"
          >
            <AppIcon name="network" :size="13.5" />
          </span>
          <span class="w-2 h-2 rounded-full bg-[var(--success)] shrink-0 lan-dot-pulse" />
          <span class="text-[12px] font-semibold tracking-tight text-[var(--text-secondary)] truncate">
            {{ headerLabel }}
          </span>
        </div>

        <div class="flex items-center gap-1.5 shrink-0">
          <span
            v-if="!isMulti"
            class="px-1.5 py-0.5 rounded-md text-[10.5px] font-mono leading-none bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-muted)]"
          >
            {{ sourcePillText }}
          </span>
          <button
            type="button"
            :title="t('common.close')"
            class="w-6 h-6 rounded-full flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors cursor-pointer"
            @click="dismiss"
          >
            <AppIcon name="close" :size="13" />
          </button>
        </div>
      </div>

      <!-- Body -->
      <div class="px-3.5 py-1 flex-1 min-h-0 flex flex-col justify-center gap-1.5">
        <div class="text-[15.5px] font-semibold text-[var(--text-primary)] truncate leading-snug">
          {{ titleText }}
        </div>

        <!-- Single device details -->
        <template v-if="!isMulti">
          <div class="flex items-center gap-1.5 min-w-0">
            <span
              class="px-1.5 py-0.5 rounded-md text-[11px] font-medium bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] truncate max-w-[230px]"
            >
              {{ deviceBadgeText(primaryDevice) }}
            </span>
            <span
              v-if="primaryDevice.os && primaryDevice.os !== primaryDevice.deviceLabel"
              class="text-[11px] text-[var(--text-muted)] truncate"
            >
              {{ primaryDevice.os }}
            </span>
          </div>
          <div
            class="px-2 py-1 rounded-lg bg-[var(--bg-elevated)]/70 border border-[var(--border-subtle)] text-[11px] font-mono text-[var(--text-muted)] truncate"
            :title="deviceMetaLine(primaryDevice)"
          >
            {{ deviceMetaLine(primaryDevice) }}
          </div>
        </template>

        <!-- Multi merged devices chips -->
        <div v-else class="flex flex-wrap gap-1 max-h-[58px] overflow-y-auto pr-0.5">
          <span
            v-for="d in devices"
            :key="d.ip"
            class="px-2 py-0.5 rounded-md text-[11px] font-mono bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)] truncate max-w-[172px]"
            :title="`lan-${d.ip} · ${deviceBadgeText(d)}`"
          >
            {{ d.ip }}<template v-if="d.deviceLabel"> · {{ d.deviceLabel }}</template>
          </span>
        </div>
      </div>

      <!-- Persistent Action Bar (no auto-dismiss) -->
      <div class="px-3.5 pt-1.5 pb-3 flex items-center gap-2 shrink-0">
        <button
          type="button"
          :disabled="acting"
          class="flex-1 inline-flex items-center justify-center gap-1.5 h-8.5 px-3 rounded-xl text-[12.5px] font-semibold bg-[var(--accent)] hover:bg-[var(--accent-hover)] disabled:opacity-60 text-white transition-colors cursor-pointer whitespace-nowrap"
          @click="handleOnlyDevices"
        >
          <AppIcon name="filter" :size="13" />
          <span>{{ onlyBtnLabel }}</span>
        </button>
        <button
          type="button"
          :disabled="acting"
          class="inline-flex items-center justify-center gap-1.5 h-8.5 px-3 rounded-xl text-[12.5px] font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] border border-[var(--border-subtle)] disabled:opacity-60 text-[var(--text-primary)] transition-colors cursor-pointer whitespace-nowrap"
          @click="handleGoSettings"
        >
          <AppIcon name="settings" :size="13" />
          <span>{{ t("lanPopup.goSettings") }}</span>
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.lan-popup-enter {
  animation: lanPopupIn 150ms cubic-bezier(0.22, 1, 0.36, 1) both;
}

.lan-dot-pulse {
  animation: lanDotPulse 1.8s ease-in-out infinite;
}

@keyframes lanPopupIn {
  from {
    opacity: 0.96;
    transform: translateY(6px) scale(0.99);
  }
  to {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
}

@keyframes lanDotPulse {
  0%, 100% {
    opacity: 1;
  }
  50% {
    opacity: 0.4;
  }
}
</style>
