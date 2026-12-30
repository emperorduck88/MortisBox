import { defineStore } from "pinia";
import { ref, watch } from "vue";
import { api, isTauriEnv, safeListen } from "@/api/tauri";
import { setLocale } from "@/i18n";
import type {
  AppSettings,
  ProxyNavigatePayload,
  ProxyStatus,
  RecordingState,
  StorageInitStatus,
  TempOrphanItem,
  UpdateStatus,
  WorkspaceNavTab,
} from "@/types/models";

export interface ProxyScrollAnchor {
  key: string;
  offset: number;
}

export type NavTab = WorkspaceNavTab | "storage" | "settings";

export const DEFAULT_WORKSPACE_ORDER: readonly WorkspaceNavTab[] = [
  "clipboard",
  "notes",
  "reminders",
  "media",
  "qrcode",
  "proxy",
];

const WORKSPACE_TAB_SET = new Set<string>(DEFAULT_WORKSPACE_ORDER);

export function normalizeWorkspaceOrder(
  order?: readonly string[] | null
): WorkspaceNavTab[] {
  const result: WorkspaceNavTab[] = [];
  if (Array.isArray(order)) {
    for (const key of order) {
      if (WORKSPACE_TAB_SET.has(key) && !result.includes(key as WorkspaceNavTab)) {
        result.push(key as WorkspaceNavTab);
      }
    }
  }
  for (const key of DEFAULT_WORKSPACE_ORDER) {
    if (!result.includes(key)) {
      result.push(key);
    }
  }
  return result;
}

export const DEFAULT_SETTINGS: AppSettings = {
  defaultsResetAt: 202612291135,
  theme: "system",
  language: "zh",
  launchAtStartup: true,
  silentStartup: true,
  closeToTray: true,
  alwaysOnTop: false,
  includePrerelease: false,
  autoSilentUpdate: true,
  modules: {
    screenshot: true,
    screenRecorder: true,
    audioRecorder: true,
    clipboard: true,
    notes: true,
    reminders: true,
    qrcode: true,
    scrollReverse: true,
    proxy: true,
  },
  workspaceOrder: [...DEFAULT_WORKSPACE_ORDER],
  hotkeys: {
    screenshot: "F1",
    toggleMainWindow: "F3",
    toggleScreenRecord: "F2",
    deskpin: "F4",
    toggleAudioRecord: "",
    toggleScrollReverse: "",
    togglePinsVisibility: "",
    quickNote: "",
    openClipboard:
      typeof navigator !== "undefined" && /Mac|iPhone|iPad|iPod/i.test(navigator.platform)
        ? "Cmd+Shift+C"
        : "Ctrl+Shift+C",
    openClipboardUrl: "Ctrl+O",
    openQrcode: "Ctrl+Q",
    toggleProxy: "",
    paused: false,
  },
  clipboard: {
    maxItems: 100,
    paused: false,
    maxImageMb: 20,
    ignoredApps: [],
    urlPopupEnabled: true,
    urlHotkeyEnabled: true,
  },
  recorder: {
    defaultResolution: "native",
    defaultFps: 60,
    recordSystemAudio: true,
    recordMicAudio: false,
    micDeviceId: "default",
    audioFormat: "m4a",
  },
  scrollReverse: {
    enabled: false,
    reverseHorizontal: false,
    mouseOnly: true,
  },
  reminders: {
    ringtone: "crystal",
    customRingtonePath: "",
    soundEnabled: true,
  },
  proxy: {
    port: 8888,
    allowLan: true,
    decryptHttps: false,
    autoSystemProxy: true,
    maxItems: 2000,
    memoryBodyBudgetMb: 64,
    inlineBodyLimitKb: 3072,
    diskBodyLimitMb: 30,
    diskQuotaMb: 500,
    upstreamMode: "auto",
    customUpstream: "",
    showProcessName: false,
    lanDevicePopupEnabled: true,
  },
  mcp: {
    enabled: false,
    port: 18888,
    token: "",
    maskSensitiveHeaders: true,
    toolGroups: {
      proxy: true,
      media: true,
      reminders: true,
      notes: true,
      clipboard: true,
    },
  },
};

export function cloneSettings(source: AppSettings): AppSettings {
  return JSON.parse(JSON.stringify(source)) as AppSettings;
}

export const useAppStore = defineStore("app", () => {
  const isMacOS = ref(
    typeof navigator !== "undefined" &&
      /mac/i.test(navigator.platform || navigator.userAgent)
  );
  const isWindows = ref(
    typeof navigator !== "undefined" &&
      /win/i.test(navigator.platform || navigator.userAgent)
  );
  const supportsScrollReverse = ref(isMacOS.value);
  const supportsDeskpin = ref(isWindows.value);
  const activeTab = ref<NavTab>("clipboard");
  const pendingNoteId = ref<string | null>(null);
  const pendingQrUrl = ref<string | null>(null);
  const pendingQrSeq = ref(0);
  const qrReturnTab = ref<NavTab | null>(null);
  const proxySelectedId = ref<string | null>(null);
  const proxyScrollAnchor = ref<ProxyScrollAnchor | null>(null);
  const proxyRunning = ref(false);
  const pendingProxyNav = ref<ProxyNavigatePayload | null>(null);
  const pendingProxyNavSeq = ref(0);
  const settings = ref<AppSettings>(cloneSettings(DEFAULT_SETTINGS));
  const storageInit = ref<StorageInitStatus | null>(null);
  const tempOrphans = ref<TempOrphanItem[]>([]);
  const recordingState = ref<RecordingState>({
    active: false,
    paused: false,
    mode: null,
    sessionId: null,
    region: null,
    elapsedMs: 0,
    rmsLevel: 0,
    width: 0,
    height: 0,
    fps: 0,
  });
  const updateStatus = ref<UpdateStatus>({
    currentVersion: "",
    latestVersion: null,
    latestTag: null,
    hasUpdate: false,
    badgeVisible: false,
    checking: false,
    updating: false,
    downloadPercent: 0,
    downloadedBytes: 0,
    totalBytes: null,
    downloadSpeedBps: 0,
    stage: "idle",
    errorMessage: null,
    releaseUrl: "https://github.com/emperorduck88/MortisBox/releases/latest",
    downloadUrl: null,
    installKind: "windows_portable",
    lastCheckedAt: null,
  });

  function applyTheme(mode: AppSettings["theme"]) {
    const root = document.documentElement;
    if (mode === "system") {
      const prefersLight = window.matchMedia(
        "(prefers-color-scheme: light)"
      ).matches;
      root.dataset.theme = prefersLight ? "light" : "dark";
    } else {
      root.dataset.theme = mode;
    }
  }

  watch(
    () => settings.value.theme,
    (mode) => applyTheme(mode),
    { immediate: true }
  );

  watch(
    () => settings.value.language,
    (lang) => setLocale(lang),
    { immediate: true }
  );

  watch(
    () => activeTab.value,
    (tab) => {
      if (tab === "settings" && updateStatus.value.badgeVisible) {
        void dismissUpdateBadge();
      }
    }
  );

  if (typeof window !== "undefined" && window.matchMedia) {
    window
      .matchMedia("(prefers-color-scheme: light)")
      .addEventListener("change", () => {
        if (settings.value.theme === "system") {
          applyTheme("system");
        }
      });
  }

  async function bootstrap() {
    try {
      const [initStatus, loadedSettings, recState, orphans, updStatus] =
        await Promise.all([
          api.getStorageInitStatus(),
          api.getSettings(),
          api.getRecordingState(),
          api.listTempOrphans(),
          api.getUpdateStatus(),
        ]);
      storageInit.value = initStatus;
      if (!Array.isArray(loadedSettings.clipboard.ignoredApps)) {
        loadedSettings.clipboard.ignoredApps = [];
      }
      if (typeof loadedSettings.clipboard.urlPopupEnabled !== "boolean") {
        loadedSettings.clipboard.urlPopupEnabled = true;
      }
      if (typeof loadedSettings.clipboard.urlHotkeyEnabled !== "boolean") {
        loadedSettings.clipboard.urlHotkeyEnabled = true;
      }
      if (typeof loadedSettings.hotkeys.openClipboardUrl !== "string") {
        loadedSettings.hotkeys.openClipboardUrl = "Ctrl+O";
      }
      if (typeof loadedSettings.hotkeys.openQrcode !== "string") {
        loadedSettings.hotkeys.openQrcode = "Ctrl+Q";
      }
      if (typeof loadedSettings.modules.qrcode !== "boolean") {
        loadedSettings.modules.qrcode = true;
      }
      if (typeof loadedSettings.modules.proxy !== "boolean") {
        loadedSettings.modules.proxy = true;
      }
      if (typeof loadedSettings.hotkeys.toggleProxy !== "string") {
        loadedSettings.hotkeys.toggleProxy = "";
      }
      if (!loadedSettings.proxy) {
        loadedSettings.proxy = cloneSettings(DEFAULT_SETTINGS).proxy;
      }
      if (typeof loadedSettings.proxy.showProcessName !== "boolean") {
        loadedSettings.proxy.showProcessName = false;
      }
      if (typeof loadedSettings.proxy.lanDevicePopupEnabled !== "boolean") {
        loadedSettings.proxy.lanDevicePopupEnabled = true;
      }
      if (!loadedSettings.mcp) {
        loadedSettings.mcp = cloneSettings(DEFAULT_SETTINGS).mcp;
      }
      if (typeof loadedSettings.mcp.maskSensitiveHeaders !== "boolean") {
        loadedSettings.mcp.maskSensitiveHeaders = true;
      }
      loadedSettings.mcp.toolGroups = {
        proxy: loadedSettings.mcp.toolGroups?.proxy ?? true,
        media: loadedSettings.mcp.toolGroups?.media ?? true,
        reminders: loadedSettings.mcp.toolGroups?.reminders ?? true,
        notes: loadedSettings.mcp.toolGroups?.notes ?? true,
        clipboard: loadedSettings.mcp.toolGroups?.clipboard ?? true,
      };
      loadedSettings.workspaceOrder = normalizeWorkspaceOrder(
        loadedSettings.workspaceOrder
      );
      settings.value = loadedSettings;
      recordingState.value = recState;
      tempOrphans.value = orphans;
      updateStatus.value = updStatus;
      applyTheme(loadedSettings.theme);
      setLocale(loadedSettings.language);
      if (loadedSettings.modules.proxy) {
        api.proxyGetStatus().then((st) => {
          proxyRunning.value = st.running;
        }).catch(() => {});
      }
    } catch {
      // Allow browser preview mode without crashing
      applyTheme(settings.value.theme);
      setLocale(settings.value.language);
    }

    await safeListen<AppSettings>("settings-changed", (updated) => {
      if (!Array.isArray(updated.clipboard.ignoredApps)) {
        updated.clipboard.ignoredApps = [];
      }
      if (typeof updated.clipboard.urlPopupEnabled !== "boolean") {
        updated.clipboard.urlPopupEnabled = true;
      }
      if (typeof updated.clipboard.urlHotkeyEnabled !== "boolean") {
        updated.clipboard.urlHotkeyEnabled = true;
      }
      if (typeof updated.hotkeys.openClipboardUrl !== "string") {
        updated.hotkeys.openClipboardUrl = "Ctrl+O";
      }
      if (typeof updated.hotkeys.openQrcode !== "string") {
        updated.hotkeys.openQrcode = "Ctrl+Q";
      }
      if (typeof updated.modules.qrcode !== "boolean") {
        updated.modules.qrcode = true;
      }
      if (typeof updated.modules.proxy !== "boolean") {
        updated.modules.proxy = true;
      }
      if (typeof updated.hotkeys.toggleProxy !== "string") {
        updated.hotkeys.toggleProxy = "";
      }
      if (!updated.proxy) {
        updated.proxy = cloneSettings(DEFAULT_SETTINGS).proxy;
      }
      if (typeof updated.proxy.showProcessName !== "boolean") {
        updated.proxy.showProcessName = false;
      }
      if (typeof updated.proxy.lanDevicePopupEnabled !== "boolean") {
        updated.proxy.lanDevicePopupEnabled = true;
      }
      if (!updated.mcp) {
        updated.mcp = cloneSettings(DEFAULT_SETTINGS).mcp;
      }
      if (typeof updated.mcp.maskSensitiveHeaders !== "boolean") {
        updated.mcp.maskSensitiveHeaders = true;
      }
      updated.mcp.toolGroups = {
        proxy: updated.mcp.toolGroups?.proxy ?? true,
        media: updated.mcp.toolGroups?.media ?? true,
        reminders: updated.mcp.toolGroups?.reminders ?? true,
        notes: updated.mcp.toolGroups?.notes ?? true,
        clipboard: updated.mcp.toolGroups?.clipboard ?? true,
      };
      updated.workspaceOrder = normalizeWorkspaceOrder(updated.workspaceOrder);
      if (!updated.modules.proxy) {
        proxyRunning.value = false;
        if (activeTab.value === "proxy") {
          activeTab.value = "clipboard";
        }
      }
      settings.value = updated;
    });
    await safeListen<ProxyStatus>("proxy-status-changed", (st) => {
      proxyRunning.value = st.running;
    });
    await safeListen<RecordingState>("recording-state", (state) => {
      recordingState.value = state;
    });
    await safeListen<NavTab>("navigate-tab", (tab) => {
      activeTab.value = tab;
    });
    await safeListen<ProxyNavigatePayload>("proxy-navigate", (payload) => {
      if (!settings.value.modules.proxy) return;
      if (payload) {
        pendingProxyNav.value = payload;
        pendingProxyNavSeq.value += 1;
      }
      activeTab.value = "proxy";
    });
    await safeListen<string>("open-note", (noteId) => {
      pendingNoteId.value = noteId;
      activeTab.value = "notes";
    });
    await safeListen<string | null>("open-qrcode", (url) => {
      if (!settings.value.modules.qrcode) return;
      if (url) {
        pendingQrUrl.value = url;
        pendingQrSeq.value += 1;
      }
      activeTab.value = "qrcode";
    });
    await safeListen<UpdateStatus>("update-status-changed", (status) => {
      updateStatus.value = status;
      if (activeTab.value === "settings" && status.badgeVisible) {
        void dismissUpdateBadge();
      }
    });
  }

  async function dismissUpdateBadge() {
    updateStatus.value.badgeVisible = false;
    if (!isTauriEnv()) return;
    try {
      updateStatus.value = await api.dismissUpdateBadge();
    } catch {
      // ignore
    }
  }

  async function checkForUpdates(silent = false): Promise<UpdateStatus> {
    if (!isTauriEnv()) {
      return updateStatus.value;
    }
    const res = await api.checkForUpdates(silent);
    updateStatus.value = res;
    return res;
  }

  async function installLatestUpdate(): Promise<void> {
    if (!isTauriEnv()) return;
    await api.installLatestUpdate();
  }

  async function updateSettings(next: AppSettings) {
    const plain = cloneSettings(next);
    plain.workspaceOrder = normalizeWorkspaceOrder(plain.workspaceOrder);
    settings.value = plain;
    if (!isTauriEnv()) {
      return;
    }
    settings.value = await api.saveSettings(plain);
  }

  async function reorderWorkspaceTabs(nextOrder: WorkspaceNavTab[]) {
    const prev = normalizeWorkspaceOrder(settings.value.workspaceOrder);
    const normalized = normalizeWorkspaceOrder(nextOrder);
    if (
      prev.length === normalized.length &&
      prev.every((key, i) => key === normalized[i])
    ) {
      return;
    }
    settings.value.workspaceOrder = normalized;
    if (!isTauriEnv()) {
      return;
    }
    try {
      const confirmed = await api.saveWorkspaceOrder(normalized);
      settings.value.workspaceOrder = normalizeWorkspaceOrder(confirmed);
    } catch (err) {
      settings.value.workspaceOrder = prev;
      throw err;
    }
  }

  async function toggleScrollReverse() {
    const next = !settings.value.scrollReverse.enabled;
    settings.value.scrollReverse.enabled = next;
    try {
      const confirmed = await api.toggleScrollReverse(next);
      settings.value.scrollReverse.enabled = confirmed;
    } catch {
      // ignore in browser preview
    }
  }

  async function toggleAlwaysOnTop() {
    const next = !settings.value.alwaysOnTop;
    settings.value.alwaysOnTop = next;
    try {
      await api.setWindowAlwaysOnTop(next);
      await api.saveSettings(cloneSettings(settings.value));
    } catch {
      // ignore in browser preview
    }
  }

  function openNoteById(noteId: string) {
    pendingNoteId.value = noteId;
    activeTab.value = "notes";
  }

  function openQrWithUrl(url: string, returnTab: NavTab | null = null) {
    if (!settings.value.modules.qrcode) return;
    pendingQrUrl.value = url;
    pendingQrSeq.value += 1;
    qrReturnTab.value = returnTab;
    activeTab.value = "qrcode";
  }

  function returnFromQr() {
    if (qrReturnTab.value) {
      const target = qrReturnTab.value;
      qrReturnTab.value = null;
      activeTab.value = target;
    }
  }

  return {
    isMacOS,
    isWindows,
    supportsScrollReverse,
    supportsDeskpin,
    activeTab,
    pendingNoteId,
    pendingQrUrl,
    pendingQrSeq,
    qrReturnTab,
    proxySelectedId,
    proxyScrollAnchor,
    proxyRunning,
    pendingProxyNav,
    pendingProxyNavSeq,
    settings,
    storageInit,
    tempOrphans,
    recordingState,
    updateStatus,
    bootstrap,
    updateSettings,
    reorderWorkspaceTabs,
    toggleScrollReverse,
    toggleAlwaysOnTop,
    openNoteById,
    openQrWithUrl,
    returnFromQr,
    dismissUpdateBadge,
    checkForUpdates,
    installLatestUpdate,
  };
});
