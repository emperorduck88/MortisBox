<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, safeListen } from "@/api/tauri";
import { useI18n } from "@/i18n";
import type { ProxyFilterConfig, ProxyLanDeviceInfo, ProxyListMode, RunningAppInfo } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppSwitch from "@/components/ui/AppSwitch.vue";

const props = defineProps<{
  config: ProxyFilterConfig;
  highlightApps?: string[];
}>();

const emit = defineEmits<{
  save: [config: ProxyFilterConfig];
}>();

const { t } = useI18n();

const appInput = ref("");
const urlInput = ref("");
const fullCapInput = ref("");
const runningApps = ref<RunningAppInfo[]>([]);
const appSearch = ref("");
const appCardRef = ref<HTMLElement | null>(null);
const activeHighlights = ref<Set<string>>(new Set());
let highlightTimer: ReturnType<typeof setTimeout> | null = null;
let unlistenLanDevice: (() => void) | null = null;

const NOISE_URL_PRESETS = [
  "*.google-analytics.com",
  "*.doubleclick.net",
  "*.sentry.io",
  "*.datadoghq.com",
  "*.windowsupdate.com",
];

const filteredRunningApps = computed(() => {
  const q = appSearch.value.trim().toLowerCase();
  const list = q
    ? runningApps.value.filter(
        (a) =>
          a.name.toLowerCase().includes(q) ||
          (a.deviceLabel || "").toLowerCase().includes(q)
      )
    : runningApps.value;
  return list.slice(0, 60);
});

async function refreshApps() {
  try {
    runningApps.value = await api.proxyListRunningApps();
  } catch {
    runningApps.value = [];
  }
}

function isHighlighted(name: string): boolean {
  return activeHighlights.value.has(name.toLowerCase());
}

function applyHighlights(names?: string[]) {
  if (!names || names.length === 0) return;
  activeHighlights.value = new Set(names.map((n) => n.toLowerCase()));
  if (highlightTimer) clearTimeout(highlightTimer);
  highlightTimer = setTimeout(() => {
    activeHighlights.value = new Set();
    highlightTimer = null;
  }, 4500);
  void refreshApps().then(() =>
    nextTick(() => {
      appCardRef.value?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    })
  );
}

watch(
  () => props.highlightApps,
  (apps) => {
    if (apps && apps.length > 0) {
      applyHighlights(apps);
    }
  },
  { immediate: true }
);

onMounted(async () => {
  void refreshApps();
  unlistenLanDevice = await safeListen<ProxyLanDeviceInfo>(
    "proxy-lan-device-updated",
    (dev) => {
      if (!dev) return;
      const idx = runningApps.value.findIndex(
        (a) => a.name.toLowerCase() === dev.clientApp.toLowerCase()
      );
      if (idx >= 0) {
        runningApps.value[idx] = {
          ...runningApps.value[idx],
          seenInProxy: true,
          deviceLabel: dev.deviceLabel || null,
          deviceKind: dev.deviceKind || null,
        };
      } else {
        runningApps.value.unshift({
          name: dev.clientApp,
          seenInProxy: true,
          deviceLabel: dev.deviceLabel || null,
          deviceKind: dev.deviceKind || null,
        });
      }
    }
  );
});

onBeforeUnmount(() => {
  unlistenLanDevice?.();
  if (highlightTimer) clearTimeout(highlightTimer);
});

function cloneCfg(): ProxyFilterConfig {
  return JSON.parse(JSON.stringify(props.config)) as ProxyFilterConfig;
}

function updateMode(kind: "app" | "url", mode: ProxyListMode) {
  const next = cloneCfg();
  if (kind === "app") next.appMode = mode;
  else next.urlMode = mode;
  emit("save", next);
}

function toggleAppInList(name: string) {
  const next = cloneCfg();
  const lower = name.toLowerCase();
  const idx = next.appList.findIndex((x) => x.toLowerCase() === lower);
  if (idx >= 0) {
    next.appList.splice(idx, 1);
  } else {
    next.appList.push(name);
  }
  emit("save", next);
}

function addAppManual() {
  const v = appInput.value.trim();
  if (!v) return;
  const next = cloneCfg();
  if (!next.appList.some((x) => x.toLowerCase() === v.toLowerCase())) {
    next.appList.push(v);
    emit("save", next);
  }
  appInput.value = "";
}

function removeApp(val: string) {
  const next = cloneCfg();
  next.appList = next.appList.filter((x) => x !== val);
  emit("save", next);
}

function addUrlEntry() {
  const v = urlInput.value.trim();
  if (!v) return;
  const next = cloneCfg();
  if (!next.urlList.some((x) => x.toLowerCase() === v.toLowerCase())) {
    next.urlList.push(v);
    emit("save", next);
  }
  urlInput.value = "";
}

function removeUrlEntry(val: string) {
  const next = cloneCfg();
  next.urlList = next.urlList.filter((x) => x !== val);
  emit("save", next);
}

function applyNoisePreset() {
  const next = cloneCfg();
  if (next.urlMode === "all") next.urlMode = "blacklist";
  for (const p of NOISE_URL_PRESETS) {
    if (!next.urlList.includes(p)) next.urlList.push(p);
  }
  emit("save", next);
}

function addFullCapturePattern() {
  const v = fullCapInput.value.trim();
  if (!v) return;
  const next = cloneCfg();
  if (!next.fullCapturePatterns.includes(v)) {
    next.fullCapturePatterns.push(v);
    emit("save", next);
  }
  fullCapInput.value = "";
}

function removeFullCapturePattern(val: string) {
  const next = cloneCfg();
  next.fullCapturePatterns = next.fullCapturePatterns.filter((x) => x !== val);
  emit("save", next);
}

function toggleBool(key: "builtinPassthroughEnabled" | "rulesOverrideFilter", val: boolean) {
  const next = cloneCfg();
  next[key] = val;
  emit("save", next);
}
</script>

<template>
  <div class="h-full overflow-y-auto space-y-3.5 pr-1 pb-2 text-[13px]">
    <!-- Global Filter Switches -->
    <div class="panel-card p-3.5 grid grid-cols-1 md:grid-cols-2 gap-3">
      <label class="flex items-center justify-between gap-3 p-2.5 rounded-xl bg-[var(--bg-elevated)]">
        <div>
          <div class="font-medium text-[13px]">{{ t("proxy.builtinPassthrough") }}</div>
          <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.builtinPassthroughDesc") }}</div>
        </div>
        <AppSwitch
          :model-value="props.config.builtinPassthroughEnabled"
          @update:model-value="toggleBool('builtinPassthroughEnabled', $event)"
        />
      </label>

      <label class="flex items-center justify-between gap-3 p-2.5 rounded-xl bg-[var(--bg-elevated)]">
        <div>
          <div class="font-medium text-[13px]">{{ t("proxy.rulesOverrideFilter") }}</div>
          <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.rulesOverrideFilterDesc") }}</div>
        </div>
        <AppSwitch
          :model-value="props.config.rulesOverrideFilter"
          @update:model-value="toggleBool('rulesOverrideFilter', $event)"
        />
      </label>
    </div>

    <!-- App Allow/Block List -->
    <div
      ref="appCardRef"
      class="panel-card p-3.5 space-y-3 transition-shadow"
      :class="activeHighlights.size > 0 && 'ring-2 ring-[var(--accent)]/60'"
    >
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div class="text-[14px] font-semibold">{{ t("proxy.appFilterTitle") }}</div>
          <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.appFilterDesc") }}</div>
        </div>
        <div class="inline-flex rounded-lg bg-[var(--bg-elevated)] p-0.5 border border-[var(--border-subtle)]">
          <button
            v-for="m in (['all', 'whitelist', 'blacklist'] as const)"
            :key="m"
            type="button"
            class="px-2.5 py-1 rounded-md text-[12px] font-medium cursor-pointer transition-colors"
            :class="
              props.config.appMode === m
                ? 'bg-[var(--accent)] text-white'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
            "
            @click="updateMode('app', m)"
          >
            {{ t(`proxy.mode.${m}`) }}
          </button>
        </div>
      </div>

      <div class="flex items-center gap-2">
        <input
          v-model="appInput"
          type="text"
          :placeholder="t('proxy.appInputPlaceholder')"
          class="flex-1 h-8.5 px-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none focus:border-[var(--accent)]"
          @keydown.enter="addAppManual"
        />
        <AppButton size="xs" @click="addAppManual">
          <AppIcon name="plus" :size="12" /> {{ t("common.add") }}
        </AppButton>
        <AppButton size="xs" variant="ghost" @click="refreshApps">
          {{ t("common.refresh") }}
        </AppButton>
      </div>

      <!-- Active App Chips -->
      <div v-if="props.config.appList.length > 0" class="flex flex-wrap gap-1.5">
        <span
          v-for="appName in props.config.appList"
          :key="appName"
          class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg bg-[var(--accent-soft)] text-[var(--accent)] text-[12px] font-mono"
        >
          {{ appName }}
          <button
            type="button"
            class="hover:text-[var(--danger)] cursor-pointer"
            @click="removeApp(appName)"
          >
            ×
          </button>
        </span>
      </div>

      <!-- Running & Seen Apps Picker -->
      <div class="p-2.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2">
        <div class="flex items-center justify-between gap-2">
          <span class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.runningAppsPicker") }}</span>
          <input
            v-model="appSearch"
            type="text"
            :aria-label="t('proxy.searchApps')"
            class="w-44 h-7 px-2 rounded-md bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[11.5px] outline-none"
          />
        </div>
        <div class="flex flex-wrap gap-1.5 max-h-28 overflow-y-auto">
          <button
            v-for="a in filteredRunningApps"
            :key="a.name"
            type="button"
            class="px-2 py-0.5 rounded-md text-[11.5px] font-mono border cursor-pointer transition-colors"
            :class="[
              props.config.appList.some((x) => x.toLowerCase() === a.name.toLowerCase())
                ? 'bg-[var(--accent)] text-white border-[var(--accent)]'
                : a.seenInProxy
                ? 'bg-[var(--success)]/12 text-[var(--success)] border-[var(--success)]/30 hover:bg-[var(--bg-hover)]'
                : 'bg-[var(--bg-surface)] text-[var(--text-secondary)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)]',
              isHighlighted(a.name) && 'ring-2 ring-[var(--accent)] ring-offset-1 ring-offset-[var(--bg-elevated)]',
            ]"
            @click="toggleAppInList(a.name)"
          >
            {{ a.seenInProxy ? "● " : "" }}{{ a.name }}<span v-if="a.deviceLabel" class="opacity-80 font-sans"> · {{ a.deviceLabel }}</span>
          </button>
        </div>
      </div>
    </div>

    <!-- URL / Domain Allow/Block List -->
    <div class="panel-card p-3.5 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div class="text-[14px] font-semibold">{{ t("proxy.urlFilterTitle") }}</div>
          <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.urlFilterDesc") }}</div>
        </div>
        <div class="flex items-center gap-2">
          <AppButton size="xs" variant="ghost" @click="applyNoisePreset">
            {{ t("proxy.addNoisePreset") }}
          </AppButton>
          <div class="inline-flex rounded-lg bg-[var(--bg-elevated)] p-0.5 border border-[var(--border-subtle)]">
            <button
              v-for="m in (['all', 'whitelist', 'blacklist'] as const)"
              :key="m"
              type="button"
              class="px-2.5 py-1 rounded-md text-[12px] font-medium cursor-pointer transition-colors"
              :class="
                props.config.urlMode === m
                  ? 'bg-[var(--accent)] text-white'
                  : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
              "
              @click="updateMode('url', m)"
            >
              {{ t(`proxy.mode.${m}`) }}
            </button>
          </div>
        </div>
      </div>

      <div class="flex items-center gap-2">
        <input
          v-model="urlInput"
          type="text"
          placeholder="*.example.com  or  https://api.prod.com/v1/*"
          class="flex-1 h-8.5 px-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none focus:border-[var(--accent)]"
          @keydown.enter="addUrlEntry"
        />
        <AppButton size="xs" @click="addUrlEntry">
          <AppIcon name="plus" :size="12" /> {{ t("common.add") }}
        </AppButton>
      </div>

      <div v-if="props.config.urlList.length > 0" class="flex flex-wrap gap-1.5">
        <span
          v-for="u in props.config.urlList"
          :key="u"
          class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[12px] font-mono"
        >
          {{ u }}
          <button
            type="button"
            class="text-[var(--text-muted)] hover:text-[var(--danger)] cursor-pointer"
            @click="removeUrlEntry(u)"
          >
            ×
          </button>
        </span>
      </div>
    </div>

    <!-- Full Capture Allowlist (for large bodies > 1MB/20MB) -->
    <div class="panel-card p-3.5 space-y-2.5">
      <div>
        <div class="text-[14px] font-semibold">{{ t("proxy.fullCaptureTitle") }}</div>
        <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.fullCaptureDesc") }}</div>
      </div>
      <div class="flex items-center gap-2">
        <input
          v-model="fullCapInput"
          type="text"
          placeholder="api.prod.com/v1/export/*"
          class="flex-1 h-8.5 px-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none focus:border-[var(--accent)]"
          @keydown.enter="addFullCapturePattern"
        />
        <AppButton size="xs" @click="addFullCapturePattern">
          <AppIcon name="plus" :size="12" /> {{ t("common.add") }}
        </AppButton>
      </div>
      <div v-if="props.config.fullCapturePatterns.length > 0" class="flex flex-wrap gap-1.5">
        <span
          v-for="p in props.config.fullCapturePatterns"
          :key="p"
          class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg bg-[var(--success)]/12 text-[var(--success)] text-[12px] font-mono"
        >
          {{ p }}
          <button
            type="button"
            class="hover:text-[var(--danger)] cursor-pointer"
            @click="removeFullCapturePattern(p)"
          >
            ×
          </button>
        </span>
      </div>
    </div>
  </div>
</template>
