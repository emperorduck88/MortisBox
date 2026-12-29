<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { api, safeListen } from "@/api/tauri";
import { useI18n, type MessageKey } from "@/i18n";
import { cloneSettings, useAppStore } from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { formatBytes } from "@/utils/format";
import { playRingtone, RINGTONE_OPTIONS } from "@/utils/sound";
import type {
  BuiltinRingtone,
  ExtensionStatus,
  McpStatus,
  PermissionItem,
  PlatformPermissions,
} from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppSwitch from "@/components/ui/AppSwitch.vue";
import HotkeyInput from "@/components/ui/HotkeyInput.vue";

const appStore = useAppStore();
const toast = useToastStore();
const { t } = useI18n();

const extensions = ref<ExtensionStatus[]>([]);
const permissions = ref<PlatformPermissions | null>(null);
const mcpStatus = ref<McpStatus>({
  running: false,
  port: appStore.settings.mcp?.port || 18888,
  endpointUrl: `http://127.0.0.1:${appStore.settings.mcp?.port || 18888}/mcp`,
  lastError: null,
});
const regeneratingMcpToken = ref(false);
const downloadingExt = ref<string | null>(null);
const blacklistInput = ref("");
let unlistenMcpStatus: (() => void) | null = null;

async function addIgnoredApp() {
  const name = blacklistInput.value.trim();
  if (!name) return;
  if (!Array.isArray(appStore.settings.clipboard.ignoredApps)) {
    appStore.settings.clipboard.ignoredApps = [];
  }
  const exists = appStore.settings.clipboard.ignoredApps.some(
    (x) => x.toLowerCase() === name.toLowerCase()
  );
  if (!exists) {
    appStore.settings.clipboard.ignoredApps.push(name);
    await commitSettings();
  }
  blacklistInput.value = "";
}

async function removeIgnoredApp(appName: string) {
  appStore.settings.clipboard.ignoredApps = (
    appStore.settings.clipboard.ignoredApps ?? []
  ).filter((x) => x !== appName);
  await commitSettings();
}

function extName(ext: ExtensionStatus): string {
  const key = `ext.${ext.id}.name` as MessageKey;
  return ext.id === "ffmpeg" || ext.id === "asr_sensevoice" ? t(key) : ext.name;
}

function extDesc(ext: ExtensionStatus): string {
  const key = `ext.${ext.id}.desc` as MessageKey;
  return ext.id === "ffmpeg" || ext.id === "asr_sensevoice" ? t(key) : ext.description;
}

function permLabel(perm: PermissionItem): string {
  if (perm.key === "ocr_language") return t("perm.ocr_language.label");
  if (perm.key === "microphone") return t("perm.microphone.label");
  if (perm.key === "screen_recording") return t("perm.screen_recording.label");
  if (perm.key === "accessibility") return t("perm.accessibility.label");
  return perm.label;
}

function permRequiredFor(perm: PermissionItem): string {
  if (perm.key === "ocr_language") return t("perm.ocr_language.req");
  if (perm.key === "microphone") return t("perm.microphone.req");
  if (perm.key === "screen_recording") return t("perm.screen_recording.req");
  if (perm.key === "accessibility") return t("perm.accessibility.req");
  return perm.requiredFor;
}

function permHint(perm: PermissionItem): string {
  if (perm.key === "ocr_language") {
    return perm.granted ? t("perm.ocr_language.ok") : t("perm.ocr_language.hint");
  }
  if (perm.key === "microphone") {
    return permissions.value?.platform === "macos"
      ? t("perm.microphone.hintMac")
      : t("perm.microphone.hint");
  }
  if (perm.key === "screen_recording") return t("perm.screen_recording.hint");
  if (perm.key === "accessibility") return t("perm.accessibility.hint");
  return perm.hint;
}

function ringtoneLabel(key: BuiltinRingtone): string {
  return t(`ringtone.${key}.label` as MessageKey);
}

function ringtoneDesc(key: BuiltinRingtone): string {
  return t(`ringtone.${key}.desc` as MessageKey);
}

async function loadMeta() {
  try {
    const [exts, perms, mcp] = await Promise.all([
      api.listExtensions(),
      api.getPermissions(),
      api.mcpGetStatus(),
    ]);
    extensions.value = exts;
    permissions.value = perms;
    mcpStatus.value = mcp;
  } catch {
    // ignore in browser preview
  }
}

onMounted(async () => {
  void loadMeta();
  if (!appStore.updateStatus.checking && !appStore.updateStatus.updating) {
    void appStore.checkForUpdates(true).catch(() => {});
  }
  unlistenMcpStatus = await safeListen<McpStatus>("mcp-status-changed", (st) => {
    if (st) mcpStatus.value = st;
  });
});

onBeforeUnmount(() => {
  unlistenMcpStatus?.();
});

async function handleRegenerateMcpToken() {
  regeneratingMcpToken.value = true;
  try {
    appStore.settings = await api.mcpRegenerateToken();
    toast.success(t("settings.mcpTokenRegenerated"));
  } catch (err) {
    toast.error(t("settings.saveFailed", { err: String(err) }));
  } finally {
    regeneratingMcpToken.value = false;
  }
}

async function copyMcpToken() {
  const token = appStore.settings.mcp.token;
  if (!token) return;
  try {
    await navigator.clipboard.writeText(token);
    toast.success(t("settings.mcpCopiedToken"));
  } catch (err) {
    toast.error(t("settings.mcpCopyFailed", { err: String(err) }));
  }
}

async function copyMcpConfig() {
  const port = mcpStatus.value.port || appStore.settings.mcp.port || 18888;
  const token = appStore.settings.mcp.token || "";
  const config = JSON.stringify(
    {
      mcpServers: {
        mortisbox: {
          url: `http://127.0.0.1:${port}/mcp`,
          headers: {
            Authorization: `Bearer ${token}`,
          },
        },
      },
    },
    null,
    2
  );
  try {
    await navigator.clipboard.writeText(config);
    toast.success(t("settings.mcpCopiedConfig"));
  } catch (err) {
    toast.error(t("settings.mcpCopyFailed", { err: String(err) }));
  }
}

async function commitSettings() {
  try {
    await appStore.updateSettings(cloneSettings(appStore.settings));
    toast.success(t("settings.saved"));
  } catch (err) {
    toast.error(t("settings.saveFailed", { err: String(err) }));
  }
}

async function toggleUnifiedRecorderModule(val: boolean) {
  appStore.settings.modules.screenRecorder = val;
  appStore.settings.modules.audioRecorder = val;
  await commitSettings();
}

async function resetHotkeys() {
  try {
    appStore.settings = await api.resetDefaultHotkeys();
    toast.success(t("settings.resetHotkeysDone"));
  } catch {
    appStore.settings.hotkeys = {
      screenshot: "F1",
      toggleMainWindow: "F3",
      toggleScreenRecord: "F2",
      deskpin: "F4",
      toggleAudioRecord: "",
      toggleScrollReverse: "",
      togglePinsVisibility: "",
      quickNote: "",
      openClipboard: /Mac|iPhone|iPad|iPod/i.test(navigator.platform)
        ? "Cmd+Shift+C"
        : "Ctrl+Shift+C",
      openClipboardUrl: "Ctrl+O",
      openQrcode: "Ctrl+Q",
      toggleProxy: "",
      paused: false,
    };
  }
}

async function pickCustomRingtone() {
  try {
    const file = await openFileDialog({
      multiple: false,
      filters: [{ name: t("settings.audioFileFilter"), extensions: ["mp3", "wav", "m4a", "ogg"] }],
    });
    if (!file || Array.isArray(file)) return;
    appStore.settings.reminders.ringtone = "custom";
    appStore.settings.reminders.customRingtonePath = file;
    await commitSettings();
  } catch (err) {
    toast.error(t("settings.pickRingtoneFailed", { err: String(err) }));
  }
}

async function handleDownloadExtension(id: "ffmpeg" | "asr_sensevoice") {
  downloadingExt.value = id;
  try {
    await api.downloadExtension(id);
    toast.success(t("settings.extDownloaded"));
    await loadMeta();
  } catch (err) {
    toast.error(t("settings.extDownloadFailed", { err: String(err) }));
  } finally {
    downloadingExt.value = null;
  }
}

async function handleUninstallExtension(id: "ffmpeg" | "asr_sensevoice") {
  try {
    await api.uninstallExtension(id);
    toast.info(t("settings.extUninstalled"));
    await loadMeta();
  } catch (err) {
    toast.error(t("settings.extUninstallFailed", { err: String(err) }));
  }
}

function updateInstallModeLabel(): string {
  const kind = appStore.updateStatus.installKind;
  if (kind === "windows_portable") return t("settings.updateModePortable");
  if (kind === "windows_installer") return t("settings.updateModeInstaller");
  if (kind === "macos_app") return t("settings.updateModeMac");
  return "";
}

async function handleCheckUpdates() {
  try {
    const res = await appStore.checkForUpdates();
    if (appStore.settings.autoSilentUpdate && res.hasUpdate && res.downloadUrl) return;
    if (res.hasUpdate && res.latestVersion) {
      if (res.stage === "building") {
        toast.info(t("settings.updateBuildingToast", { ver: res.latestVersion }));
      } else {
        toast.info(t("settings.updateFoundToast", { ver: res.latestVersion }));
      }
    } else {
      toast.success(t("settings.updateLatestToast"));
    }
  } catch (err) {
    toast.error(t("settings.updateCheckFailed", { err: String(err) }));
  }
}

async function handleUpdatePreference() {
  await commitSettings();
  if (appStore.settings.autoSilentUpdate) {
    await appStore.checkForUpdates(true).catch(() => {});
  } else {
    await handleCheckUpdates();
  }
}

async function handleInstallUpdate() {
  try {
    await appStore.installLatestUpdate();
  } catch (err) {
    toast.error(t("settings.updateError", { err: String(err) }));
  }
}

function formatUpdateDownloadDetail(): string {
  const dl = appStore.updateStatus.downloadedBytes ?? 0;
  const total = appStore.updateStatus.totalBytes ?? 0;
  const speed = appStore.updateStatus.downloadSpeedBps ?? 0;
  const parts: string[] = [];
  if (total > 0) {
    parts.push(`${formatBytes(dl)} / ${formatBytes(total)}`);
  } else if (dl > 0) {
    parts.push(formatBytes(dl));
  }
  if (speed > 0) {
    parts.push(`${formatBytes(speed)}/s`);
  }
  return parts.join(" · ");
}

async function openReleasePage() {
  try {
    await api.openUrlInBrowser(appStore.updateStatus.releaseUrl);
  } catch (err) {
    toast.error(t("clipboard.openUrlFailed", { err: String(err) }));
  }
}

// Sticky quick-jump directory (matches rendered top-to-bottom section order)
const scrollContainerRef = ref<HTMLDivElement | null>(null);
const activeSectionId = ref("sec-update");

const settingsNavItems = computed(() => {
  const items: { id: string; label: string }[] = [
    { id: "sec-update", label: t("settings.navUpdate") },
    { id: "sec-general", label: t("settings.navGeneral") },
    { id: "sec-hotkeys", label: t("settings.navHotkeys") },
  ];
  if (appStore.settings.modules.clipboard) {
    items.push({ id: "sec-clipboard", label: t("settings.navClipboard") });
  }
  if (appStore.supportsScrollReverse && appStore.settings.modules.scrollReverse) {
    items.push({ id: "sec-scroll", label: t("settings.navScrollReverse") });
  }
  if (appStore.settings.modules.reminders) {
    items.push({ id: "sec-reminders", label: t("settings.navReminders") });
  }
  if (appStore.settings.modules.proxy) {
    items.push({ id: "sec-proxy", label: t("settings.navProxy") });
  }
  items.push(
    { id: "sec-mcp", label: t("settings.navMcp") },
    { id: "sec-extensions", label: t("settings.navExtensions") }
  );
  return items;
});

function jumpToSection(id: string) {
  const container = scrollContainerRef.value;
  if (!container) return;
  const el = container.querySelector<HTMLElement>(`#${id}`);
  if (!el) return;
  activeSectionId.value = id;
  el.scrollIntoView({ behavior: "smooth", block: "start" });
}

function updateActiveSectionOnScroll() {
  const container = scrollContainerRef.value;
  if (!container) return;
  const list = settingsNavItems.value;
  if (list.length === 0) return;
  if (container.scrollTop + container.clientHeight >= container.scrollHeight - 12) {
    activeSectionId.value = list[list.length - 1].id;
    return;
  }
  const topLine = container.getBoundingClientRect().top + 88;
  let current = list[0].id;
  for (const item of list) {
    const el = container.querySelector<HTMLElement>(`#${item.id}`);
    if (!el) continue;
    if (el.getBoundingClientRect().top <= topLine) {
      current = item.id;
    }
  }
  activeSectionId.value = current;
}
</script>

<template>
  <div
    ref="scrollContainerRef"
    class="h-full overflow-y-auto space-y-4 pr-1 pb-6"
    @scroll="updateActiveSectionOnScroll"
  >
    <h1 class="text-[20px] font-bold tracking-tight text-[var(--text-primary)]">
      {{ t("settings.title") }}
    </h1>

    <!-- Sticky Quick-Jump Directory -->
    <nav
      class="sticky top-0 z-20 -mx-1 px-1 py-1.5 bg-[var(--bg-base)]/90 backdrop-blur-md border-b border-[var(--border-subtle)]/70 flex items-center gap-1.5 overflow-x-auto"
    >
      <button
        v-for="item in settingsNavItems"
        :key="item.id"
        type="button"
        class="shrink-0 px-2.5 py-1 rounded-full text-[12px] font-medium transition-colors cursor-pointer"
        :class="
          activeSectionId === item.id
            ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
            : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
        "
        @click="jumpToSection(item.id)"
      >
        {{ item.label }}
      </button>
    </nav>

    <!-- Version & Updates (Top) -->
    <section id="sec-update" class="panel-card p-4.5 space-y-3 scroll-mt-14">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="min-w-0 space-y-1">
          <div class="flex flex-wrap items-center gap-2">
            <h3 class="text-[15px] font-semibold text-[var(--text-primary)]">
              {{ t("settings.updateTitle") }}
            </h3>
            <span
              v-if="appStore.updateStatus.currentVersion"
              class="px-2 py-0.5 rounded-md text-[11.5px] font-mono bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-secondary)]"
            >
              {{ t("settings.currentVersion", { ver: appStore.updateStatus.currentVersion }) }}
            </span>
            <span
              v-if="updateInstallModeLabel()"
              class="px-2 py-0.5 rounded-md text-[11.5px] bg-[var(--bg-elevated)] text-[var(--text-muted)]"
            >
              {{ updateInstallModeLabel() }}
            </span>
            <span
              v-if="appStore.updateStatus.hasUpdate && appStore.updateStatus.latestVersion"
              class="px-2 py-0.5 rounded-full text-[11.5px] font-semibold bg-[var(--accent-soft)] text-[var(--accent)]"
            >
              v{{ appStore.updateStatus.latestVersion }}
            </span>
          </div>

          <p
            class="text-[12.5px] leading-relaxed"
            :class="
              appStore.updateStatus.stage === 'error'
                ? 'text-[var(--danger)]'
                : appStore.updateStatus.hasUpdate
                  ? 'text-[var(--accent)]'
                  : 'text-[var(--text-muted)]'
            "
          >
            <template v-if="appStore.updateStatus.stage === 'checking'">
              {{ t("settings.updateChecking") }}
            </template>
            <template v-else-if="appStore.updateStatus.stage === 'downloading'">
              {{
                formatUpdateDownloadDetail()
                  ? t("settings.updateDownloadingDetail", {
                      pct: Math.round(appStore.updateStatus.downloadPercent),
                      detail: formatUpdateDownloadDetail(),
                    })
                  : t("settings.updateDownloading", {
                      pct: Math.round(appStore.updateStatus.downloadPercent),
                    })
              }}
            </template>
            <template v-else-if="appStore.updateStatus.stage === 'extracting'">
              {{ t("settings.updateExtracting") }}
            </template>
            <template v-else-if="appStore.updateStatus.stage === 'installing'">
              {{ t("settings.updateInstalling") }}
            </template>
            <template v-else-if="appStore.updateStatus.stage === 'error'">
              {{
                t("settings.updateError", {
                  err: appStore.updateStatus.errorMessage || "",
                })
              }}
            </template>
            <template
              v-else-if="appStore.updateStatus.stage === 'building' && appStore.updateStatus.latestVersion"
            >
              {{
                t("settings.updateBuilding", {
                  ver: appStore.updateStatus.latestVersion,
                })
              }}
            </template>
            <template
              v-else-if="appStore.updateStatus.hasUpdate && appStore.updateStatus.latestVersion"
            >
              {{
                appStore.updateStatus.buildingVersion
                  ? t("settings.updateAvailableWithBuilding", {
                      ver: appStore.updateStatus.latestVersion,
                      building: appStore.updateStatus.buildingVersion,
                    })
                  : t("settings.updateAvailable", {
                      ver: appStore.updateStatus.latestVersion,
                    })
              }}
            </template>
            <template v-else-if="appStore.updateStatus.stage === 'up_to_date'">
              {{ t("settings.updateUpToDate") }}
            </template>
            <template v-else>
              {{ t("settings.updateIdleHint") }}
            </template>
          </p>
        </div>

        <div class="flex items-center gap-2 shrink-0">
          <AppButton
            size="xs"
            :disabled="appStore.updateStatus.checking || appStore.updateStatus.updating"
            @click="handleCheckUpdates"
          >
            <AppIcon
              name="rotate-cw"
              :size="13"
              :class="appStore.updateStatus.checking ? 'animate-spin' : ''"
            />
            {{
              appStore.updateStatus.checking
                ? t("settings.updateChecking")
                : t("settings.updateCheck")
            }}
          </AppButton>

          <AppButton
            v-if="appStore.updateStatus.hasUpdate && appStore.updateStatus.downloadUrl"
            size="xs"
            variant="primary"
            :disabled="appStore.updateStatus.updating"
            @click="handleInstallUpdate"
          >
            <AppIcon name="download" :size="13" />
            {{
              appStore.updateStatus.updating
                ? appStore.updateStatus.stage === "extracting" ||
                  appStore.updateStatus.stage === "installing"
                  ? t("settings.updateInstalling")
                  : `${Math.round(appStore.updateStatus.downloadPercent)}%`
                : t("settings.updateNow")
            }}
          </AppButton>

          <AppButton
            size="xs"
            variant="ghost"
            :title="t('settings.updateViewRelease')"
            @click="openReleasePage"
          >
            <AppIcon name="external-link" :size="14" />
          </AppButton>
        </div>
      </div>

      <!-- Download / Install Progress Bar -->
      <div
        v-if="appStore.updateStatus.updating"
        class="w-full h-1.5 rounded-full bg-[var(--bg-elevated)] overflow-hidden"
      >
        <div
          class="h-full rounded-full bg-[var(--accent)] transition-all duration-150"
          :class="
            appStore.updateStatus.stage === 'extracting' ||
            appStore.updateStatus.stage === 'installing'
              ? 'animate-pulse'
              : ''
          "
          :style="{
            width:
              appStore.updateStatus.stage === 'extracting' ||
              appStore.updateStatus.stage === 'installing'
                ? '100%'
                : `${Math.max(4, Math.min(100, appStore.updateStatus.downloadPercent))}%`,
          }"
        />
      </div>

      <!-- Beta Pre-release Channel Toggle -->
      <div class="flex items-center justify-between pt-3 border-t border-[var(--border-subtle)]">
        <div class="text-[14px] font-medium">{{ t("settings.updateBetaChannel") }}</div>
        <AppSwitch
          v-model="appStore.settings.includePrerelease"
          :disabled="appStore.updateStatus.checking || appStore.updateStatus.updating"
          @update:model-value="handleUpdatePreference"
        />
      </div>
      <div class="flex items-center justify-between">
        <div class="text-[14px] font-medium">{{ t("settings.autoSilentUpdate") }}</div>
        <AppSwitch
          v-model="appStore.settings.autoSilentUpdate"
          :disabled="appStore.updateStatus.checking || appStore.updateStatus.updating"
          @update:model-value="$event ? handleUpdatePreference() : commitSettings()"
        />
      </div>
    </section>

    <!-- General & Startup -->
    <section id="sec-general" class="panel-card p-4.5 space-y-3.5 scroll-mt-14">
      <h3 class="text-[15px] font-semibold text-[var(--text-primary)]">
        {{ t("settings.general") }}
      </h3>

      <div class="flex items-center justify-between gap-4">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.theme") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">
            {{ t("settings.themeDesc") }}
          </div>
        </div>
        <select
          v-model="appStore.settings.theme"
          class="h-8.5 px-3 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px]"
          @change="commitSettings"
        >
          <option value="system">{{ t("settings.themeSystem") }}</option>
          <option value="dark">{{ t("settings.themeDark") }}</option>
          <option value="light">{{ t("settings.themeLight") }}</option>
          <option value="mint">{{ t("settings.themeMint") }}</option>
        </select>
      </div>

      <div class="flex items-center justify-between gap-4">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.language") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">
            {{ t("settings.languageDesc") }}
          </div>
        </div>
        <select
          v-model="appStore.settings.language"
          class="h-8.5 px-3 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px]"
          @change="commitSettings"
        >
          <option value="zh">{{ t("settings.langZh") }}</option>
          <option value="en">{{ t("settings.langEn") }}</option>
        </select>
      </div>

      <div class="flex items-center justify-between gap-4">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.autostart") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">{{ t("settings.autostartDesc") }}</div>
        </div>
        <AppSwitch
          v-model="appStore.settings.launchAtStartup"
          @update:model-value="commitSettings"
        />
      </div>

      <div class="flex items-center justify-between gap-4">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.silentStartup") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">{{ t("settings.silentStartupDesc") }}</div>
        </div>
        <AppSwitch
          v-model="appStore.settings.silentStartup"
          @update:model-value="commitSettings"
        />
      </div>

      <div class="flex items-center justify-between gap-4">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.closeToTray") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">
            {{ t("settings.closeToTrayDesc") }}
          </div>
        </div>
        <AppSwitch
          v-model="appStore.settings.closeToTray"
          @update:model-value="commitSettings"
        />
      </div>
    </section>

    <!-- Modular switches -->
    <section class="panel-card p-4.5 space-y-3">
      <h3 class="text-[15px] font-semibold">{{ t("settings.modules") }}</h3>
      <div class="grid grid-cols-2 gap-2.5 text-[13.5px]">
        <label class="flex items-center justify-between p-3 rounded-xl bg-[var(--bg-elevated)]">
          <span>{{ t("settings.modScreenshot") }}</span>
          <AppSwitch v-model="appStore.settings.modules.screenshot" @update:model-value="commitSettings" />
        </label>
        <label class="flex items-center justify-between p-3 rounded-xl bg-[var(--bg-elevated)]">
          <span>{{ t("settings.modRecorder") }}</span>
          <AppSwitch
            :model-value="appStore.settings.modules.screenRecorder || appStore.settings.modules.audioRecorder"
            @update:model-value="toggleUnifiedRecorderModule"
          />
        </label>
        <label class="flex items-center justify-between p-3 rounded-xl bg-[var(--bg-elevated)]">
          <span>{{ t("settings.modClipboard") }}</span>
          <AppSwitch v-model="appStore.settings.modules.clipboard" @update:model-value="commitSettings" />
        </label>
        <label class="flex items-center justify-between p-3 rounded-xl bg-[var(--bg-elevated)]">
          <span>{{ t("settings.modNotes") }}</span>
          <AppSwitch v-model="appStore.settings.modules.notes" @update:model-value="commitSettings" />
        </label>
        <label class="flex items-center justify-between p-3 rounded-xl bg-[var(--bg-elevated)]">
          <span>{{ t("settings.modReminders") }}</span>
          <AppSwitch v-model="appStore.settings.modules.reminders" @update:model-value="commitSettings" />
        </label>
        <label class="flex items-center justify-between p-3 rounded-xl bg-[var(--bg-elevated)]">
          <span>{{ t("settings.modQrcode") }}</span>
          <AppSwitch v-model="appStore.settings.modules.qrcode" @update:model-value="commitSettings" />
        </label>
        <label class="flex items-center justify-between p-3 rounded-xl bg-[var(--bg-elevated)]">
          <span>{{ t("settings.modProxy") }}</span>
          <AppSwitch v-model="appStore.settings.modules.proxy" @update:model-value="commitSettings" />
        </label>
      </div>
    </section>

    <!-- Hotkeys -->
    <section id="sec-hotkeys" class="panel-card p-4.5 space-y-3.5 scroll-mt-14">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <h3 class="text-[15px] font-semibold">{{ t("settings.hotkeys") }}</h3>
        <div class="flex items-center gap-3">
          <label class="inline-flex items-center gap-2 text-[12.5px] text-[var(--text-secondary)]">
            <AppSwitch
              v-model="appStore.settings.hotkeys.paused"
              @update:model-value="commitSettings"
            />
            {{ t("settings.pauseAllHotkeys") }}
          </label>
          <AppButton size="xs" @click="resetHotkeys">{{ t("settings.resetDefault") }}</AppButton>
        </div>
      </div>

      <div class="grid grid-cols-1 md:grid-cols-2 gap-3 pt-1">
        <div class="flex items-center justify-between gap-2 text-[13.5px]">
          <span>{{ t("settings.hkScreenshot") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.screenshot"
            placeholder="F1"
            @update:model-value="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2 text-[13.5px]">
          <span>{{ t("settings.hkToggleMain") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.toggleMainWindow"
            placeholder="F3"
            @update:model-value="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2 text-[13.5px]">
          <span>{{ t("settings.hkToggleRecord") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.toggleScreenRecord"
            placeholder="F2"
            @update:model-value="commitSettings"
          />
        </div>
        <div
          v-if="appStore.supportsDeskpin"
          class="flex items-center justify-between gap-2 text-[13.5px]"
        >
          <span>{{ t("settings.hkDeskpin") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.deskpin"
            placeholder="F4"
            @update:model-value="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2 text-[13.5px]">
          <span>{{ t("settings.hkOpenClipboardUrl") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.openClipboardUrl"
            placeholder="Ctrl+O"
            @update:model-value="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2 text-[13.5px]">
          <span>{{ t("settings.hkOpenClipboard") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.openClipboard"
            @update:model-value="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2 text-[13.5px]">
          <span>{{ t("settings.hkOpenQrcode") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.openQrcode"
            placeholder="Ctrl+Q"
            @update:model-value="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2 text-[13.5px]">
          <span>{{ t("settings.hkQuickNote") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.quickNote"
            @update:model-value="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2 text-[13.5px]">
          <span>{{ t("settings.hkTogglePins") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.togglePinsVisibility"
            @update:model-value="commitSettings"
          />
        </div>
        <div
          v-if="appStore.supportsScrollReverse"
          class="flex items-center justify-between gap-2 text-[13.5px]"
        >
          <span>{{ t("settings.hkScrollReverse") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.toggleScrollReverse"
            @update:model-value="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2 text-[13.5px]">
          <span>{{ t("settings.hkToggleProxy") }}</span>
          <HotkeyInput
            v-model="appStore.settings.hotkeys.toggleProxy"
            @update:model-value="commitSettings"
          />
        </div>
      </div>
    </section>

    <!-- Clipboard (only rendered when module is enabled) -->
    <section
      id="sec-clipboard"
      v-if="appStore.settings.modules.clipboard"
      class="panel-card p-4.5 space-y-3.5 scroll-mt-14"
    >
      <h3 class="text-[15px] font-semibold">
        {{ t("settings.clipboardSection") }}
      </h3>

      <div class="flex items-center justify-between gap-4">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.clipboardLimit") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">
            {{ t("settings.clipboardLimitDesc") }}
          </div>
        </div>
        <div class="flex items-center gap-2.5">
          <input
            v-model.number="appStore.settings.clipboard.maxItems"
            type="range"
            min="1"
            max="200"
            class="w-32 accent-[var(--accent)]"
            @change="commitSettings"
          />
          <span class="w-9 text-right font-mono text-[14px] font-semibold">
            {{ appStore.settings.clipboard.maxItems }}
          </span>
        </div>
      </div>

      <div class="flex items-center justify-between gap-4 pt-3 border-t border-[var(--border-subtle)]">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.clipboardUrlPopup") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">
            {{ t("settings.clipboardUrlPopupDesc") }}
          </div>
        </div>
        <AppSwitch
          v-model="appStore.settings.clipboard.urlPopupEnabled"
          @update:model-value="commitSettings"
        />
      </div>

      <div class="flex items-center justify-between gap-4 pt-3 border-t border-[var(--border-subtle)]">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.clipboardUrlHotkey") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">
            {{ t("settings.clipboardUrlHotkeyDesc") }}
          </div>
        </div>
        <AppSwitch
          v-model="appStore.settings.clipboard.urlHotkeyEnabled"
          @update:model-value="commitSettings"
        />
      </div>

      <!-- Ignored Apps Blacklist (default empty) -->
      <div class="pt-3 border-t border-[var(--border-subtle)] space-y-2.5">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.clipboardBlacklist") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">
            {{ t("settings.clipboardBlacklistDesc") }}
          </div>
        </div>
        <div class="flex items-center gap-2">
          <input
            v-model="blacklistInput"
            type="text"
            :placeholder="t('settings.clipboardBlacklistPlaceholder')"
            class="flex-1 h-8.5 px-3 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)] text-[13px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)]"
            @keydown.enter.prevent="addIgnoredApp"
          />
          <AppButton size="xs" variant="primary" @click="addIgnoredApp">
            <AppIcon name="plus" :size="13" /> {{ t("settings.clipboardBlacklistAdd") }}
          </AppButton>
        </div>
        <div
          v-if="(appStore.settings.clipboard.ignoredApps ?? []).length > 0"
          class="flex flex-wrap gap-1.5"
        >
          <span
            v-for="appName in appStore.settings.clipboard.ignoredApps"
            :key="appName"
            class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-[12px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-primary)]"
          >
            {{ appName }}
            <button
              type="button"
              class="text-[var(--text-muted)] hover:text-[var(--danger)] cursor-pointer leading-none"
              @click="removeIgnoredApp(appName)"
            >
              ×
            </button>
          </span>
        </div>
        <div v-else class="text-[12px] text-[var(--text-muted)]">
          {{ t("settings.clipboardBlacklistEmpty") }}
        </div>
      </div>
    </section>

    <!-- macOS Scroll Reverse -->
    <section
      id="sec-scroll"
      v-if="appStore.supportsScrollReverse && appStore.settings.modules.scrollReverse"
      class="panel-card p-4.5 scroll-mt-14"
    >
      <div class="flex items-center justify-between gap-4">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.scrollReverse") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">{{ t("settings.scrollReverseDesc") }}</div>
        </div>
        <div class="flex items-center gap-3 shrink-0">
          <label class="inline-flex items-center gap-1.5 text-[12.5px] text-[var(--text-secondary)]">
            <input
              v-model="appStore.settings.scrollReverse.reverseHorizontal"
              type="checkbox"
              @change="commitSettings"
            />
            {{ t("settings.includeHorizontal") }}
          </label>
          <AppSwitch
            v-model="appStore.settings.scrollReverse.enabled"
            @update:model-value="commitSettings"
          />
        </div>
      </div>
    </section>

    <!-- Reminder ringtone (only rendered when module is enabled) -->
    <section
      id="sec-reminders"
      v-if="appStore.settings.modules.reminders"
      class="panel-card p-4.5 space-y-3 scroll-mt-14"
    >
      <h3 class="text-[15px] font-semibold">{{ t("settings.ringtone") }}</h3>
      <div class="grid grid-cols-2 gap-2.5">
        <div
          v-for="opt in RINGTONE_OPTIONS"
          :key="opt.key"
          class="p-3 rounded-xl border cursor-pointer flex items-center justify-between gap-2 transition-colors"
          :class="
            appStore.settings.reminders.ringtone === opt.key
              ? 'border-[var(--accent)] bg-[var(--accent-soft)]'
              : 'border-[var(--border-subtle)] bg-[var(--bg-elevated)] hover:border-[var(--border-strong)]'
          "
          @click="
            opt.key === 'custom'
              ? pickCustomRingtone()
              : ((appStore.settings.reminders.ringtone = opt.key), commitSettings())
          "
        >
          <div class="min-w-0">
            <div class="text-[13.5px] font-semibold">{{ ringtoneLabel(opt.key) }}</div>
            <div class="text-[12px] text-[var(--text-muted)] truncate mt-0.5">{{ ringtoneDesc(opt.key) }}</div>
          </div>
          <button
            type="button"
            class="p-1.5 rounded-lg hover:bg-black/15 cursor-pointer shrink-0"
            :title="t('settings.previewSound')"
            @click.stop="
              playRingtone(opt.key, appStore.settings.reminders.customRingtonePath)
            "
          >
            <AppIcon name="volume" :size="15" />
          </button>
        </div>
      </div>
    </section>

    <!-- Network Proxy Settings (only rendered when module is enabled) -->
    <section
      id="sec-proxy"
      v-if="appStore.settings.modules.proxy"
      class="panel-card p-4.5 space-y-3.5 scroll-mt-14"
    >
      <div>
        <h3 class="text-[15px] font-semibold">{{ t("settings.proxySection") }}</h3>
        <p class="text-[12.5px] text-[var(--text-muted)] mt-0.5">
          {{ t("settings.proxySectionDesc") }}
        </p>
      </div>

      <div class="grid grid-cols-1 md:grid-cols-2 gap-3 text-[13.5px]">
        <div class="flex items-center justify-between gap-2">
          <span>{{ t("settings.proxyPort") }}</span>
          <input
            v-model.number="appStore.settings.proxy.port"
            type="number"
            min="1024"
            max="65535"
            class="no-spin w-24 h-8 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[13px] outline-none"
            @change="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2">
          <span>{{ t("settings.proxyMaxItems") }}</span>
          <input
            v-model.number="appStore.settings.proxy.maxItems"
            type="number"
            min="100"
            max="10000"
            class="w-24 h-8 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[13px] outline-none"
            @change="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2">
          <span>{{ t("settings.proxyMemBudget") }}</span>
          <input
            v-model.number="appStore.settings.proxy.memoryBodyBudgetMb"
            type="number"
            min="8"
            max="512"
            class="w-24 h-8 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[13px] outline-none"
            @change="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2">
          <span>{{ t("settings.proxyInlineLimit") }}</span>
          <input
            v-model.number="appStore.settings.proxy.inlineBodyLimitKb"
            type="number"
            min="64"
            max="16384"
            class="w-24 h-8 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[13px] outline-none"
            @change="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2">
          <span>{{ t("settings.proxyDiskBodyLimit") }}</span>
          <input
            v-model.number="appStore.settings.proxy.diskBodyLimitMb"
            type="number"
            min="1"
            max="200"
            class="w-24 h-8 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[13px] outline-none"
            @change="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2">
          <span>{{ t("settings.proxyDiskQuota") }}</span>
          <input
            v-model.number="appStore.settings.proxy.diskQuotaMb"
            type="number"
            min="20"
            max="2048"
            class="w-24 h-8 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[13px] outline-none"
            @change="commitSettings"
          />
        </div>
      </div>

      <div class="flex items-center justify-between gap-4 pt-2 border-t border-[var(--border-subtle)]">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.proxyDecryptHttps") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">{{ t("settings.proxyDecryptHttpsDesc") }}</div>
        </div>
        <AppSwitch
          v-model="appStore.settings.proxy.decryptHttps"
          @update:model-value="commitSettings"
        />
      </div>

      <div class="flex items-center justify-between gap-4 pt-2 border-t border-[var(--border-subtle)]">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.proxyAutoSysProxy") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">{{ t("settings.proxyAutoSysProxyDesc") }}</div>
        </div>
        <AppSwitch
          v-model="appStore.settings.proxy.autoSystemProxy"
          @update:model-value="commitSettings"
        />
      </div>

      <div class="flex items-center justify-between gap-4 pt-2 border-t border-[var(--border-subtle)]">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.proxyShowProcessName") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">{{ t("settings.proxyShowProcessNameDesc") }}</div>
        </div>
        <AppSwitch
          v-model="appStore.settings.proxy.showProcessName"
          @update:model-value="commitSettings"
        />
      </div>

      <div class="flex items-center justify-between gap-4 pt-2 border-t border-[var(--border-subtle)]">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.proxyLanDevicePopup") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">{{ t("settings.proxyLanDevicePopupDesc") }}</div>
        </div>
        <AppSwitch
          v-model="appStore.settings.proxy.lanDevicePopupEnabled"
          @update:model-value="commitSettings"
        />
      </div>

      <div class="flex flex-wrap items-center justify-between gap-3 pt-2 border-t border-[var(--border-subtle)]">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.proxyUpstream") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">{{ t("settings.proxyUpstreamDesc") }}</div>
        </div>
        <div class="flex items-center gap-2">
          <select
            v-model="appStore.settings.proxy.upstreamMode"
            class="h-8.5 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px]"
            @change="commitSettings"
          >
            <option value="auto">{{ t("settings.proxyUpstreamAuto") }}</option>
            <option value="direct">{{ t("settings.proxyUpstreamDirect") }}</option>
            <option value="custom">{{ t("settings.proxyUpstreamCustom") }}</option>
          </select>
          <input
            v-if="appStore.settings.proxy.upstreamMode === 'custom'"
            v-model="appStore.settings.proxy.customUpstream"
            type="text"
            placeholder="http://127.0.0.1:7890"
            class="w-48 h-8.5 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12.5px] outline-none"
            @change="commitSettings"
          />
        </div>
      </div>
    </section>

    <!-- Local MCP Server -->
    <section id="sec-mcp" class="panel-card p-4.5 space-y-3.5 scroll-mt-14">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="min-w-0">
          <div class="flex flex-wrap items-center gap-2">
            <h3 class="text-[15px] font-semibold">{{ t("settings.mcpSection") }}</h3>
            <span
              class="px-2 py-0.5 rounded-full text-[11.5px] font-medium"
              :class="
                mcpStatus.running
                  ? 'bg-[var(--success)]/15 text-[var(--success)]'
                  : mcpStatus.lastError
                    ? 'bg-[var(--danger)]/15 text-[var(--danger)]'
                    : 'bg-[var(--bg-elevated)] text-[var(--text-muted)]'
              "
            >
              {{
                mcpStatus.running
                  ? t("settings.mcpRunning")
                  : mcpStatus.lastError
                    ? t("settings.mcpError")
                    : t("settings.mcpStopped")
              }}
            </span>
          </div>
        </div>
        <AppButton
          v-if="appStore.settings.mcp.token"
          size="xs"
          variant="primary"
          @click="copyMcpConfig"
        >
          <AppIcon name="copy" :size="13" /> {{ t("settings.mcpCopyConfig") }}
        </AppButton>
      </div>

      <p v-if="mcpStatus.lastError" class="text-[12.5px] text-[var(--danger)]">
        {{ mcpStatus.lastError }}
      </p>

      <div class="flex items-center justify-between gap-4">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.mcpEnable") }}</div>
        </div>
        <AppSwitch
          v-model="appStore.settings.mcp.enabled"
          @update:model-value="commitSettings"
        />
      </div>

      <div class="grid grid-cols-1 md:grid-cols-2 gap-3 text-[13.5px] pt-2 border-t border-[var(--border-subtle)]">
        <div class="flex items-center justify-between gap-2">
          <span>{{ t("settings.mcpPort") }}</span>
          <input
            v-model.number="appStore.settings.mcp.port"
            type="number"
            min="1024"
            max="65535"
            class="no-spin w-24 h-8 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[13px] outline-none"
            @change="commitSettings"
          />
        </div>
        <div class="flex items-center justify-between gap-2 min-w-0">
          <span class="shrink-0">{{ t("settings.mcpEndpoint") }}</span>
          <span class="font-mono text-[12.5px] text-[var(--text-secondary)] truncate selectable">
            http://127.0.0.1:{{ appStore.settings.mcp.port || 18888 }}/mcp
          </span>
        </div>
      </div>

      <div class="space-y-2 pt-2 border-t border-[var(--border-subtle)]">
        <div class="text-[14px] font-medium">{{ t("settings.mcpToken") }}</div>
        <div class="flex items-center gap-2">
          <input
            :value="appStore.settings.mcp.token"
            type="text"
            readonly
            placeholder="—"
            class="flex-1 min-w-0 h-8.5 px-3 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12.5px] text-[var(--text-secondary)] outline-none selectable"
          />
          <AppButton
            size="xs"
            :disabled="!appStore.settings.mcp.token"
            @click="copyMcpToken"
          >
            <AppIcon name="copy" :size="13" /> {{ t("settings.mcpCopyToken") }}
          </AppButton>
          <AppButton
            size="xs"
            :disabled="regeneratingMcpToken"
            @click="handleRegenerateMcpToken"
          >
            <AppIcon name="rotate-cw" :size="13" :class="regeneratingMcpToken ? 'animate-spin' : ''" />
            {{ t("settings.mcpRegenerate") }}
          </AppButton>
        </div>
      </div>

      <div class="flex items-center justify-between gap-4 pt-2 border-t border-[var(--border-subtle)]">
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.mcpMaskHeaders") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">
            {{ t("settings.mcpMaskHeadersDesc") }}
          </div>
        </div>
        <AppSwitch
          v-model="appStore.settings.mcp.maskSensitiveHeaders"
          @update:model-value="commitSettings"
        />
      </div>

      <div
        v-if="appStore.settings.mcp.enabled"
        class="space-y-2.5 pt-2 border-t border-[var(--border-subtle)]"
      >
        <div>
          <div class="text-[14px] font-medium">{{ t("settings.mcpToolGroups") }}</div>
          <div class="text-[12.5px] text-[var(--text-muted)]">
            {{ t("settings.mcpToolGroupsDesc") }}
          </div>
        </div>
        <div class="grid grid-cols-1 gap-2">
          <div
            v-for="grp in [
              { key: 'proxy', title: 'settings.mcpGroupProxy', desc: 'settings.mcpGroupProxyDesc' },
              { key: 'media', title: 'settings.mcpGroupMedia', desc: 'settings.mcpGroupMediaDesc' },
              { key: 'reminders', title: 'settings.mcpGroupReminders', desc: 'settings.mcpGroupRemindersDesc' },
              { key: 'notes', title: 'settings.mcpGroupNotes', desc: 'settings.mcpGroupNotesDesc' },
              { key: 'clipboard', title: 'settings.mcpGroupClipboard', desc: 'settings.mcpGroupClipboardDesc' },
            ] as const"
            :key="grp.key"
            class="px-3 py-2 rounded-lg bg-[var(--bg-elevated)] flex items-center justify-between gap-4"
          >
            <div class="min-w-0">
              <div class="text-[13px] font-medium">{{ t(grp.title) }}</div>
              <div class="text-[11.5px] text-[var(--text-muted)] truncate">{{ t(grp.desc) }}</div>
            </div>
            <AppSwitch
              v-model="appStore.settings.mcp.toolGroups[grp.key]"
              @update:model-value="commitSettings"
            />
          </div>
        </div>
      </div>
    </section>

    <!-- Optional On-Demand Extensions (FFmpeg & SenseVoice ASR) -->
    <section id="sec-extensions" class="panel-card p-4.5 space-y-3 scroll-mt-14">
      <div>
        <h3 class="text-[15px] font-semibold">{{ t("settings.extensions") }}</h3>
        <p class="text-[12.5px] text-[var(--text-muted)] mt-0.5">
          {{ t("settings.extensionsDesc") }}
        </p>
      </div>
      <div
        v-for="ext in extensions"
        :key="ext.id"
        class="p-3.5 rounded-xl bg-[var(--bg-elevated)] flex items-center justify-between gap-4"
      >
        <div class="min-w-0">
          <div class="text-[14px] font-semibold flex items-center gap-2">
            <span>{{ extName(ext) }}</span>
            <span
              class="px-2 py-0.5 rounded-md text-[11.5px] font-medium"
              :class="
                ext.installed
                  ? 'bg-[var(--success)]/15 text-[var(--success)]'
                  : 'bg-[var(--bg-hover)] text-[var(--text-muted)]'
              "
            >
              {{
                ext.installed
                  ? t("settings.installed", { size: formatBytes(ext.byteSize) })
                  : t("settings.approxMb", { mb: ext.estimatedDownloadMb })
              }}
            </span>
          </div>
          <div class="text-[12.5px] text-[var(--text-muted)] mt-1 leading-relaxed">{{ extDesc(ext) }}</div>
        </div>
        <div class="shrink-0">
          <AppButton
            v-if="!ext.installed"
            size="xs"
            variant="primary"
            :disabled="downloadingExt === ext.id"
            @click="handleDownloadExtension(ext.id)"
          >
            <AppIcon name="download" :size="13" />
            {{ downloadingExt === ext.id ? t("settings.downloading") : t("settings.download") }}
          </AppButton>
          <AppButton
            v-else
            size="xs"
            variant="danger"
            @click="handleUninstallExtension(ext.id)"
          >
            {{ t("settings.uninstall") }}
          </AppButton>
        </div>
      </div>
    </section>

    <!-- Platform permissions checklist -->
    <section v-if="permissions" class="panel-card p-4.5 space-y-2.5">
      <div class="flex items-center justify-between">
        <h3 class="text-[15px] font-semibold">
          {{ t("settings.permissions", { platform: permissions.platform === "macos" ? "macOS" : "Windows" }) }}
        </h3>
        <AppButton size="xs" variant="ghost" @click="loadMeta">{{ t("common.refresh") }}</AppButton>
      </div>
      <div
        v-for="perm in permissions.items"
        :key="perm.key"
        class="p-3 rounded-xl bg-[var(--bg-elevated)] flex items-center justify-between gap-3"
      >
        <div>
          <div class="text-[13.5px] font-semibold flex items-center gap-2">
            <span
              class="w-2.5 h-2.5 rounded-full"
              :class="perm.granted ? 'bg-[var(--success)]' : 'bg-[var(--warning)]'"
            />
            <span>{{ permLabel(perm) }}</span>
            <span class="text-[12px] font-normal text-[var(--text-muted)]">
              {{ t("settings.usedFor", { purpose: permRequiredFor(perm) }) }}
            </span>
          </div>
          <div class="text-[12.5px] text-[var(--text-muted)] mt-1">{{ permHint(perm) }}</div>
        </div>
        <AppButton
          v-if="!perm.granted"
          size="xs"
          @click="api.openPermissionSettings(perm.key)"
        >
          {{ t("settings.grant") }}
        </AppButton>
      </div>
    </section>
  </div>
</template>
