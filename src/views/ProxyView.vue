<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { save as saveFileDialog } from "@tauri-apps/plugin-dialog";
import { api, safeListen } from "@/api/tauri";
import { useI18n } from "@/i18n";
import { useAppStore } from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { formatBytes } from "@/utils/format";
import {
  highlightJsonHtml,
  highlightPlainSearch,
  tryFormatJson,
} from "@/utils/jsonHighlight";
import type {
  ProxyBodyPayload,
  ProxyExchangeDetail,
  ProxyExchangeSummary,
  ProxyFilterConfig,
  ProxyReplayRequest,
  ProxyRule,
  ProxyRuleGroup,
  ProxyStatus,
} from "@/types/models";
import type { PreviewMediaPayload } from "@/components/ui/MediaLightbox.vue";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import ProxyCertModal from "@/components/proxy/ProxyCertModal.vue";
import ProxyRuleModal from "@/components/proxy/ProxyRuleModal.vue";
import ProxyReplayModal from "@/components/proxy/ProxyReplayModal.vue";
import ProxyRulesPane from "@/components/proxy/ProxyRulesPane.vue";
import ProxyFilterPane from "@/components/proxy/ProxyFilterPane.vue";

const emit = defineEmits<{
  preview: [media: PreviewMediaPayload];
}>();

const appStore = useAppStore();
const toast = useToastStore();
const { t } = useI18n();

type SubView = "traffic" | "rules" | "filters";
type TypeFilter = "all" | "api" | "asset" | "image" | "error";
type DetailTab = "overview" | "reqHeaders" | "reqBody" | "resHeaders" | "resBody" | "diff";

const subView = ref<SubView>("traffic");
const status = ref<ProxyStatus>({
  running: false,
  paused: false,
  port: appStore.settings.proxy.port || 8888,
  allowLan: appStore.settings.proxy.allowLan,
  decryptHttps: appStore.settings.proxy.decryptHttps,
  lanIp: null,
  certDownloadUrl: null,
  systemProxyEnabled: false,
  caExists: false,
  caTrusted: false,
  caFingerprint: "",
  caCertPath: "",
  upstreamEffective: null,
  capturedCount: 0,
  memBodyBytes: 0,
  diskBodyBytes: 0,
  activeRuleCount: 0,
  hasSysproxyBackup: false,
});

const portInput = ref<number>(appStore.settings.proxy.port || 8888);
const togglingProxy = ref(false);
const togglingSysProxy = ref(false);

// Traffic list & selection
const exchanges = ref<ProxyExchangeSummary[]>([]);
const selectedId = ref<string | null>(null);
const detail = ref<ProxyExchangeDetail | null>(null);
const detailTab = ref<DetailTab>("resBody");
const loadingDetail = ref(false);
const loadingBodySide = ref<"request" | "response" | null>(null);

// Filters
const searchQuery = ref("");
const typeFilter = ref<TypeFilter>("all");
const onlyRewritten = ref(false);
const bodySearch = ref("");
const bodyViewMode = ref<"pretty" | "raw">("pretty");

// Rules & Filter Config
const ruleGroups = ref<ProxyRuleGroup[]>([]);
const rules = ref<ProxyRule[]>([]);
const selectedGroupId = ref("default");
const filterConfig = ref<ProxyFilterConfig>({
  appMode: "all",
  appList: [],
  urlMode: "all",
  urlList: [],
  builtinPassthroughEnabled: true,
  rulesOverrideFilter: true,
  fullCapturePatterns: [],
});

// Modals
const showCertModal = ref(false);
const showRuleModal = ref(false);
const editingRule = ref<ProxyRule | null>(null);
const showReplayModal = ref(false);
const replayDraft = ref<ProxyReplayRequest | null>(null);
const replaying = ref(false);

// Context menu
const ctxMenu = ref<{ x: number; y: number; item: ProxyExchangeSummary } | null>(null);

// Resizable split pane
const splitRatio = ref(0.46);
const splitContainerRef = ref<HTMLElement | null>(null);
let draggingSplit = false;

// Zero-dependency fixed-row-height virtual scrolling
const ROW_HEIGHT = 50;
const OVERSCAN = 8;
const listScrollRef = ref<HTMLElement | null>(null);
const scrollTop = ref(0);
const viewportHeight = ref(500);
let resizeObserver: ResizeObserver | null = null;

let unlistenBatch: (() => void) | null = null;
let unlistenStatus: (() => void) | null = null;

function classifyExchange(item: ProxyExchangeSummary): "api" | "asset" | "image" | "other" {
  const ct = (item.contentType || "").toLowerCase();
  if (ct.startsWith("image/")) return "image";
  if (
    ct.includes("json") ||
    ct.includes("xml") ||
    ct.includes("graphql") ||
    ct.includes("x-www-form-urlencoded") ||
    item.path.toLowerCase().includes("/api/")
  ) {
    return "api";
  }
  if (
    ct.includes("javascript") ||
    ct.includes("css") ||
    ct.includes("font") ||
    ct.includes("html")
  ) {
    return "asset";
  }
  return "other";
}

const filteredExchanges = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  const tf = typeFilter.value;
  const onlyRw = onlyRewritten.value;
  const result: ProxyExchangeSummary[] = [];
  for (let i = 0; i < exchanges.value.length; i++) {
    const item = exchanges.value[i];
    if (onlyRw && !item.hasRewrite && item.matchedRules.length === 0) continue;
    if (tf === "error") {
      if (!item.error && item.status > 0 && item.status < 400) continue;
    } else if (tf !== "all") {
      if (classifyExchange(item) !== tf) continue;
    }
    if (q) {
      const hay = `${item.method} ${item.status} ${item.url} ${item.clientApp} ${item.matchedRules.join(" ")}`.toLowerCase();
      if (!hay.includes(q)) continue;
    }
    result.push(item);
  }
  return result;
});

const totalVirtualHeight = computed(() => filteredExchanges.value.length * ROW_HEIGHT);
const startIndex = computed(() =>
  Math.max(0, Math.floor(scrollTop.value / ROW_HEIGHT) - OVERSCAN)
);
const endIndex = computed(() =>
  Math.min(
    filteredExchanges.value.length,
    Math.ceil((scrollTop.value + viewportHeight.value) / ROW_HEIGHT) + OVERSCAN
  )
);
const visibleItems = computed(() =>
  filteredExchanges.value.slice(startIndex.value, endIndex.value)
);
const topOffsetPx = computed(() => startIndex.value * ROW_HEIGHT);

function handleListScroll(e: Event) {
  const el = e.target as HTMLElement;
  scrollTop.value = el.scrollTop;
}

function isScrolledNearBottom(): boolean {
  const el = listScrollRef.value;
  if (!el) return true;
  return el.scrollHeight - el.scrollTop - el.clientHeight < ROW_HEIGHT * 2;
}

function scrollToBottom() {
  const el = listScrollRef.value;
  if (!el) return;
  requestAnimationFrame(() => {
    el.scrollTop = el.scrollHeight;
  });
}

function statusBadgeClass(s: number, err: string | null): string {
  if (err || s === 0 || s >= 500) return "bg-[var(--danger)]/15 text-[var(--danger)]";
  if (s >= 400) return "bg-[var(--warning)]/15 text-[var(--warning)]";
  if (s >= 300) return "bg-[var(--accent-soft)] text-[var(--accent)]";
  return "bg-[var(--success)]/15 text-[var(--success)]";
}

function methodColorClass(m: string): string {
  switch (m.toUpperCase()) {
    case "POST":
      return "text-[var(--warning)]";
    case "PUT":
    case "PATCH":
      return "text-[var(--accent)]";
    case "DELETE":
      return "text-[var(--danger)]";
    default:
      return "text-[var(--success)]";
  }
}

function renderBodyHtml(payload: ProxyBodyPayload | undefined): string {
  if (!payload || !payload.text) return "";
  if (bodyViewMode.value === "pretty") {
    const { formatted, isJson } = tryFormatJson(payload.text);
    if (isJson) return highlightJsonHtml(formatted, bodySearch.value);
  }
  return highlightPlainSearch(payload.text, bodySearch.value);
}

const reqBodyHtml = computed(() => renderBodyHtml(detail.value?.reqBody));
const resBodyHtml = computed(() => renderBodyHtml(detail.value?.resBody));

function imageDataUrl(payload: ProxyBodyPayload | undefined): string {
  if (!payload || !payload.isImage || !payload.base64) return "";
  const mime = payload.contentType.split(";")[0].trim() || "image/png";
  return `data:${mime};base64,${payload.base64}`;
}

function openImageLightbox(payload: ProxyBodyPayload | undefined) {
  const src = imageDataUrl(payload);
  if (!src) return;
  emit("preview", {
    kind: "image",
    relPath: src,
    title: detail.value?.summary.path || "Image",
  });
}

async function refreshAllMeta() {
  try {
    const [st, list, groups, allRules, fCfg] = await Promise.all([
      api.proxyGetStatus(),
      api.proxyListExchanges(),
      api.proxyListRuleGroups(),
      api.proxyListRules(),
      api.proxyGetFilterConfig(),
    ]);
    status.value = st;
    portInput.value = st.port;
    exchanges.value = list;
    ruleGroups.value = groups;
    if (!groups.some((g) => g.id === selectedGroupId.value) && groups[0]) {
      selectedGroupId.value = groups[0].id;
    }
    rules.value = allRules;
    filterConfig.value = fCfg;
  } catch {
    // browser preview fallback
  }
}

async function selectExchange(id: string) {
  selectedId.value = id;
  loadingDetail.value = true;
  bodySearch.value = "";
  try {
    detail.value = await api.proxyGetExchangeDetail(id);
  } catch {
    detail.value = null;
  } finally {
    loadingDetail.value = false;
  }
}

async function handleToggleProxy() {
  togglingProxy.value = true;
  try {
    if (status.value.running) {
      status.value = await api.proxyStop();
      toast.info(t("proxy.stoppedToast"));
    } else {
      const p = Math.min(65535, Math.max(1024, Number(portInput.value) || 8888));
      status.value = await api.proxyStart({ port: p });
      toast.success(t("proxy.startedToast", { port: status.value.port }));
    }
  } catch (err) {
    toast.error(String(err));
  } finally {
    togglingProxy.value = false;
  }
}

async function handleToggleSystemProxy() {
  if (!status.value.running) {
    toast.info(t("proxy.startFirstHint"));
    return;
  }
  togglingSysProxy.value = true;
  try {
    status.value = await api.proxyToggleSystemProxy(!status.value.systemProxyEnabled);
    toast.success(
      status.value.systemProxyEnabled
        ? t("proxy.sysProxyOnToast")
        : t("proxy.sysProxyOffToast")
    );
  } catch (err) {
    toast.error(String(err));
  } finally {
    togglingSysProxy.value = false;
  }
}

async function handleToggleLan(allowLan: boolean) {
  try {
    if (status.value.running) {
      status.value = await api.proxyStart({
        port: status.value.port,
        allowLan,
        enableSystemProxy: status.value.systemProxyEnabled,
      });
    } else {
      const next = JSON.parse(JSON.stringify(appStore.settings));
      next.proxy.allowLan = allowLan;
      await appStore.updateSettings(next);
      status.value = await api.proxyGetStatus();
    }
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleEmergencyRestore() {
  try {
    status.value = await api.proxyEmergencyRestoreSystemProxy();
    toast.success(t("proxy.sysProxyRestoredToast"));
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleTogglePause() {
  try {
    status.value = await api.proxySetPaused(!status.value.paused);
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleClear() {
  try {
    status.value = await api.proxyClearExchanges();
    exchanges.value = [];
    selectedId.value = null;
    detail.value = null;
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleLoadBody(side: "request" | "response", full: boolean) {
  if (!detail.value) return;
  loadingBodySide.value = side;
  try {
    const payload = await api.proxyLoadBody(detail.value.summary.id, side, full);
    if (side === "request") {
      detail.value = { ...detail.value, reqBody: payload };
    } else {
      detail.value = { ...detail.value, resBody: payload };
    }
  } catch (err) {
    toast.error(String(err));
  } finally {
    loadingBodySide.value = null;
  }
}

async function handleSaveBody(side: "request" | "response") {
  if (!detail.value) return;
  try {
    const target = await saveFileDialog({
      defaultPath: `proxy-${side}-${detail.value.summary.seq}.txt`,
    });
    if (!target) return;
    const bytes = await api.proxySaveBodyToFile(detail.value.summary.id, side, target);
    toast.success(t("proxy.savedBodyToast", { size: formatBytes(bytes) }));
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleCopyText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast.success(t("proxy.copied"));
  } catch {
    toast.error(t("proxy.copyFailed"));
  }
}

async function handleSaveToNote() {
  if (!detail.value) return;
  try {
    await api.proxyExchangeToNote(detail.value.summary.id);
    toast.success(t("proxy.savedToNote"));
  } catch (err) {
    toast.error(String(err));
  }
}

function handleSendUrlToQr() {
  if (!detail.value) return;
  appStore.openQrWithUrl(detail.value.summary.url);
}

async function addFullCaptureForUrl(url: string, host: string) {
  const pathPart = (() => {
    try {
      const u = new URL(url);
      return `${u.host}${u.pathname}`;
    } catch {
      return host;
    }
  })();
  const next: ProxyFilterConfig = JSON.parse(JSON.stringify(filterConfig.value));
  if (!next.fullCapturePatterns.includes(pathPart)) {
    next.fullCapturePatterns.push(pathPart);
    filterConfig.value = await api.proxySaveFilterConfig(next);
  }
  toast.success(t("proxy.addedFullCaptureToast", { pattern: pathPart }));
}

function openReplayFromDetail(forceFull = true) {
  if (!detail.value) {
    replayDraft.value = null;
    showReplayModal.value = true;
    return;
  }
  replayDraft.value = {
    method: detail.value.summary.method,
    url: detail.value.summary.url,
    headers: detail.value.reqHeaders.map((h) => ({ ...h })),
    bodyText: detail.value.reqBody.text || "",
    forceFullCapture: forceFull,
    skipTlsVerify: false,
  };
  showReplayModal.value = true;
}

async function quickReplayForceCapture() {
  if (!detail.value) return;
  const method = detail.value.summary.method.toUpperCase();
  if (method !== "GET" && method !== "HEAD" && method !== "OPTIONS") {
    // Let user confirm/edit non-idempotent requests in the replay modal
    openReplayFromDetail(true);
    return;
  }
  replaying.value = true;
  try {
    const res = await api.proxyReplayRequest({
      method,
      url: detail.value.summary.url,
      headers: detail.value.reqHeaders.map((h) => ({ ...h })),
      bodyText: detail.value.reqBody.text || null,
      forceFullCapture: true,
      skipTlsVerify: false,
    });
    toast.success(t("proxy.replayedToast", { status: res.status }));
    await selectExchange(res.id);
  } catch (err) {
    toast.error(String(err));
  } finally {
    replaying.value = false;
  }
}

async function handleSendReplay(req: ProxyReplayRequest) {
  replaying.value = true;
  try {
    const res = await api.proxyReplayRequest(req);
    showReplayModal.value = false;
    toast.success(t("proxy.replayedToast", { status: res.status }));
    await selectExchange(res.id);
  } catch (err) {
    toast.error(String(err));
  } finally {
    replaying.value = false;
  }
}

function openQuickRuleFromExchange(
  item: ProxyExchangeSummary,
  kind: "map_remote" | "mock" | "header"
) {
  const originAndPath = `${item.scheme}://${item.host}${item.path.split("?")[0]}`;
  const mockBody =
    kind === "mock" && detail.value?.summary.id === item.id && detail.value.resBody.text
      ? detail.value.resBody.text
      : '{\n  "code": 0,\n  "data": {}\n}';
  editingRule.value = {
    id: "",
    groupId: selectedGroupId.value || ruleGroups.value[0]?.id || "default",
    name: `${kind === "map_remote" ? "Map" : kind === "mock" ? "Mock" : "Header"} ${item.path.split("?")[0]}`,
    enabled: true,
    sortOrder: rules.value.length,
    matchPattern: kind === "map_remote" ? `${originAndPath}*` : originAndPath,
    matchType: "wildcard",
    methods: [],
    ruleKind: kind,
    mapRemoteUrl: kind === "map_remote" ? "http://127.0.0.1:3000" : "",
    rewriteHost: true,
    rewriteCookie: true,
    autoCors: true,
    skipTlsVerify: false,
    headerOps:
      kind === "header"
        ? [{ target: "request", action: "set", name: "X-Custom-Header", value: "1" }]
        : [],
    mockStatus: item.status || 200,
    mockContentType: item.contentType || "application/json; charset=utf-8",
    mockBody,
    mapLocalPath: "",
    createdAt: 0,
    updatedAt: 0,
  };
  showRuleModal.value = true;
}

// Rule Group & Rule CRUD handlers
async function handleCreateGroup(name: string) {
  try {
    const saved = await api.proxyUpsertRuleGroup({
      id: "",
      name,
      enabled: true,
      sortOrder: ruleGroups.value.length,
      createdAt: 0,
      updatedAt: 0,
    });
    ruleGroups.value = await api.proxyListRuleGroups();
    selectedGroupId.value = saved.id;
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleToggleGroup(group: ProxyRuleGroup, enabled: boolean) {
  try {
    await api.proxyUpsertRuleGroup({ ...group, enabled });
    ruleGroups.value = await api.proxyListRuleGroups();
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleDeleteGroup(id: string) {
  try {
    await api.proxyDeleteRuleGroup(id);
    ruleGroups.value = await api.proxyListRuleGroups();
    rules.value = await api.proxyListRules();
    if (ruleGroups.value[0]) selectedGroupId.value = ruleGroups.value[0].id;
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleSaveRule(rule: ProxyRule) {
  try {
    await api.proxyUpsertRule(rule);
    rules.value = await api.proxyListRules();
    showRuleModal.value = false;
    editingRule.value = null;
    toast.success(t("proxy.ruleSavedToast"));
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleToggleRule(rule: ProxyRule, enabled: boolean) {
  try {
    await api.proxyUpsertRule({ ...rule, enabled });
    rules.value = await api.proxyListRules();
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleDeleteRule(id: string) {
  try {
    await api.proxyDeleteRule(id);
    rules.value = await api.proxyListRules();
  } catch (err) {
    toast.error(String(err));
  }
}

async function handleSaveFilterConfig(next: ProxyFilterConfig) {
  try {
    filterConfig.value = await api.proxySaveFilterConfig(next);
  } catch (err) {
    toast.error(String(err));
  }
}

// Context menu actions (one-click allow/block app or domain)
function openContextMenu(ev: MouseEvent, item: ProxyExchangeSummary) {
  ev.preventDefault();
  ctxMenu.value = { x: ev.clientX, y: ev.clientY, item };
}

function closeContextMenu() {
  ctxMenu.value = null;
}

async function quickFilterApp(appName: string, mode: "whitelist" | "blacklist") {
  closeContextMenu();
  const next: ProxyFilterConfig = JSON.parse(JSON.stringify(filterConfig.value));
  next.appMode = mode;
  if (!next.appList.some((x) => x.toLowerCase() === appName.toLowerCase())) {
    next.appList.push(appName);
  }
  await handleSaveFilterConfig(next);
  toast.success(
    mode === "whitelist"
      ? t("proxy.onlyAppToast", { app: appName })
      : t("proxy.ignoreAppToast", { app: appName })
  );
}

async function quickFilterHost(host: string, mode: "whitelist" | "blacklist") {
  closeContextMenu();
  const cleanHost = host.split(":")[0];
  const next: ProxyFilterConfig = JSON.parse(JSON.stringify(filterConfig.value));
  next.urlMode = mode;
  if (!next.urlList.some((x) => x.toLowerCase() === cleanHost.toLowerCase())) {
    next.urlList.push(cleanHost);
  }
  await handleSaveFilterConfig(next);
  toast.success(
    mode === "whitelist"
      ? t("proxy.onlyHostToast", { host: cleanHost })
      : t("proxy.ignoreHostToast", { host: cleanHost })
  );
}

async function quickCopyCurlFromCtx(item: ProxyExchangeSummary) {
  closeContextMenu();
  try {
    const d = await api.proxyGetExchangeDetail(item.id);
    await handleCopyText(d.curlCommand);
  } catch (err) {
    toast.error(String(err));
  }
}

// Resizable split drag
function startSplitDrag(ev: MouseEvent) {
  ev.preventDefault();
  draggingSplit = true;
}

function onWindowMouseMove(ev: MouseEvent) {
  if (!draggingSplit || !splitContainerRef.value) return;
  const rect = splitContainerRef.value.getBoundingClientRect();
  if (rect.width <= 0) return;
  const ratio = (ev.clientX - rect.left) / rect.width;
  splitRatio.value = Math.min(0.72, Math.max(0.28, ratio));
}

function onWindowMouseUp() {
  draggingSplit = false;
}

watch(subView, (v) => {
  if (v === "traffic") {
    requestAnimationFrame(() => {
      if (listScrollRef.value) {
        viewportHeight.value = listScrollRef.value.clientHeight || 500;
      }
    });
  }
});

onMounted(async () => {
  await refreshAllMeta();

  unlistenBatch = await safeListen<ProxyExchangeSummary[]>(
    "proxy-exchanges-batch",
    (batch) => {
      if (!batch || batch.length === 0) return;
      const stickBottom = isScrolledNearBottom();
      const maxCap = Math.max(100, appStore.settings.proxy.maxItems || 2000);
      const merged = exchanges.value.concat(batch);
      if (merged.length > maxCap) {
        exchanges.value = merged.slice(merged.length - maxCap);
      } else {
        exchanges.value = merged;
      }
      status.value.capturedCount = exchanges.value.length;
      if (stickBottom) scrollToBottom();
    }
  );

  unlistenStatus = await safeListen<ProxyStatus>("proxy-status-changed", (st) => {
    status.value = st;
  });

  if (listScrollRef.value && typeof ResizeObserver !== "undefined") {
    viewportHeight.value = listScrollRef.value.clientHeight || 500;
    resizeObserver = new ResizeObserver((entries) => {
      for (const entry of entries) {
        viewportHeight.value = entry.contentRect.height || 500;
      }
    });
    resizeObserver.observe(listScrollRef.value);
  }

  window.addEventListener("mousemove", onWindowMouseMove);
  window.addEventListener("mouseup", onWindowMouseUp);
  window.addEventListener("click", closeContextMenu);
});

onBeforeUnmount(() => {
  unlistenBatch?.();
  unlistenStatus?.();
  resizeObserver?.disconnect();
  window.removeEventListener("mousemove", onWindowMouseMove);
  window.removeEventListener("mouseup", onWindowMouseUp);
  window.removeEventListener("click", closeContextMenu);
});
</script>

<template>
  <div class="h-full flex flex-col gap-2.5 min-h-0">
    <!-- Top Control Bar -->
    <div class="panel-card px-3 py-2 flex flex-wrap items-center justify-between gap-2 shrink-0">
      <div class="flex flex-wrap items-center gap-2">
        <!-- Start / Stop Proxy -->
        <AppButton
          size="xs"
          :variant="status.running ? 'danger' : 'primary'"
          :disabled="togglingProxy"
          @click="handleToggleProxy"
        >
          <AppIcon :name="status.running ? 'stop' : 'play'" :size="12" />
          {{ status.running ? t("proxy.stop") : t("proxy.start") }}
        </AppButton>

        <!-- Port input -->
        <div class="inline-flex items-center gap-1 px-2 h-7 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[12px]">
          <span
            class="w-2 h-2 rounded-full"
            :class="status.running ? 'bg-[var(--success)]' : 'bg-[var(--text-muted)]'"
          />
          <span class="text-[var(--text-muted)] font-mono">:</span>
          <input
            v-model.number="portInput"
            type="number"
            min="1024"
            max="65535"
            :disabled="status.running"
            class="w-12 bg-transparent font-mono text-[12px] outline-none disabled:opacity-70"
          />
        </div>

        <!-- System Proxy Toggle -->
        <button
          type="button"
          :disabled="togglingSysProxy || !status.running"
          class="h-7 px-2.5 rounded-lg border text-[12px] font-medium inline-flex items-center gap-1.5 transition-colors cursor-pointer disabled:opacity-45"
          :class="
            status.systemProxyEnabled
              ? 'bg-[var(--success)]/15 border-[var(--success)]/45 text-[var(--success)]'
              : 'bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
          "
          :title="t('proxy.sysProxyTooltip')"
          @click="handleToggleSystemProxy"
        >
          <AppIcon name="globe" :size="13" />
          <span>{{
            status.systemProxyEnabled ? t("proxy.sysProxyOn") : t("proxy.sysProxyOff")
          }}</span>
        </button>

        <!-- Cert & Mobile QR Setup -->
        <button
          type="button"
          class="h-7 px-2.5 rounded-lg border text-[12px] font-medium inline-flex items-center gap-1.5 transition-colors cursor-pointer"
          :class="
            status.caTrusted
              ? 'bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
              : 'bg-[var(--warning)]/15 border-[var(--warning)]/45 text-[var(--warning)]'
          "
          @click="showCertModal = true"
        >
          <AppIcon :name="status.caTrusted ? 'shield-check' : 'shield'" :size="13" />
          <span>{{ status.caTrusted ? t("proxy.certReady") : t("proxy.certSetup") }}</span>
        </button>

        <!-- Emergency Restore (only when backup snapshot exists) -->
        <AppButton
          v-if="status.hasSysproxyBackup && !status.running"
          size="xs"
          variant="danger"
          @click="handleEmergencyRestore"
        >
          {{ t("proxy.emergencyRestore") }}
        </AppButton>

        <span
          v-if="status.upstreamEffective"
          class="hidden xl:inline-flex items-center px-2 h-6 rounded-md bg-[var(--bg-elevated)] text-[11px] font-mono text-[var(--text-muted)]"
          :title="t('proxy.upstreamTooltip')"
        >
          ↑ {{ status.upstreamEffective }}
        </span>
      </div>

      <!-- Right: Sub-view tabs + Quick Actions -->
      <div class="flex items-center gap-1.5">
        <div class="inline-flex rounded-lg bg-[var(--bg-elevated)] p-0.5 border border-[var(--border-subtle)]">
          <button
            type="button"
            class="px-2.5 py-1 rounded-md text-[12px] font-medium cursor-pointer transition-colors"
            :class="
              subView === 'traffic'
                ? 'bg-[var(--accent)] text-white'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
            "
            @click="subView = 'traffic'"
          >
            {{ t("proxy.tabTraffic") }}
          </button>
          <button
            type="button"
            class="px-2.5 py-1 rounded-md text-[12px] font-medium cursor-pointer transition-colors"
            :class="
              subView === 'rules'
                ? 'bg-[var(--accent)] text-white'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
            "
            @click="subView = 'rules'"
          >
            {{ t("proxy.tabRules") }}
            <span v-if="status.activeRuleCount > 0" class="ml-0.5 opacity-85">
              ({{ status.activeRuleCount }})
            </span>
          </button>
          <button
            type="button"
            class="px-2.5 py-1 rounded-md text-[12px] font-medium cursor-pointer transition-colors"
            :class="
              subView === 'filters'
                ? 'bg-[var(--accent)] text-white'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
            "
            @click="subView = 'filters'"
          >
            {{ t("proxy.tabFilters") }}
          </button>
        </div>

        <template v-if="subView === 'traffic'">
          <AppButton
            size="xs"
            variant="ghost"
            :title="t('proxy.composeRequest')"
            @click="
              replayDraft = null;
              showReplayModal = true;
            "
          >
            <AppIcon name="send" :size="13" />
          </AppButton>
          <AppButton
            size="xs"
            variant="ghost"
            :title="status.paused ? t('proxy.resumeCapture') : t('proxy.pauseCapture')"
            @click="handleTogglePause"
          >
            <AppIcon :name="status.paused ? 'play' : 'pause'" :size="13" />
          </AppButton>
          <AppButton
            size="xs"
            variant="ghost"
            :title="t('proxy.clearList')"
            @click="handleClear"
          >
            <AppIcon name="trash" :size="13" />
          </AppButton>
        </template>
      </div>
    </div>

    <!-- ==================== Traffic Sub-View ==================== -->
    <template v-if="subView === 'traffic'">
      <!-- Filter Bar -->
      <div class="flex flex-wrap items-center gap-2 shrink-0">
        <div class="relative flex-1 min-w-[200px]">
          <AppIcon
            name="search"
            :size="14"
            class="absolute left-2.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)] pointer-events-none"
          />
          <input
            v-model="searchQuery"
            type="text"
            :placeholder="t('proxy.searchPlaceholder')"
            class="w-full h-8 pl-8 pr-3 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[12.5px] outline-none focus:border-[var(--accent)]"
          />
        </div>

        <div class="inline-flex items-center gap-1">
          <button
            v-for="tf in (['all', 'api', 'asset', 'image', 'error'] as const)"
            :key="tf"
            type="button"
            class="h-7 px-2.5 rounded-lg text-[12px] border cursor-pointer transition-colors"
            :class="
              typeFilter === tf
                ? 'bg-[var(--accent-soft)] border-[var(--accent)] text-[var(--accent)] font-medium'
                : 'bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
            "
            @click="typeFilter = tf"
          >
            {{ t(`proxy.type.${tf}`) }}
          </button>
        </div>

        <button
          type="button"
          class="h-7 px-2.5 rounded-lg text-[12px] border inline-flex items-center gap-1 cursor-pointer transition-colors"
          :class="
            onlyRewritten
              ? 'bg-[var(--warning)]/15 border-[var(--warning)]/45 text-[var(--warning)] font-medium'
              : 'bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
          "
          @click="onlyRewritten = !onlyRewritten"
        >
          <AppIcon name="zap" :size="12" />
          {{ t("proxy.onlyRewritten") }}
        </button>

        <span class="text-[11px] font-mono text-[var(--text-muted)] ml-auto">
          {{ filteredExchanges.length }}/{{ exchanges.length }}
          <template v-if="status.memBodyBytes > 0 || status.diskBodyBytes > 0">
            · RAM {{ formatBytes(status.memBodyBytes) }}
            <template v-if="status.diskBodyBytes > 0">
              · Temp {{ formatBytes(status.diskBodyBytes) }}
            </template>
          </template>
        </span>
      </div>

      <!-- Split Pane: Virtual List + Inspector -->
      <div
        ref="splitContainerRef"
        class="flex-1 flex min-h-0 min-w-0 gap-0 overflow-hidden"
      >
        <!-- Left: Virtualized Request List -->
        <div
          class="panel-card flex flex-col min-h-0 min-w-0 overflow-hidden"
          :style="{ width: `${splitRatio * 100}%` }"
        >
          <div
            ref="listScrollRef"
            class="flex-1 overflow-y-auto min-h-0 relative"
            @scroll="handleListScroll"
          >
            <div
              v-if="filteredExchanges.length === 0"
              class="h-full flex flex-col items-center justify-center text-center px-6 text-[var(--text-muted)] gap-2"
            >
              <AppIcon name="network" :size="28" class="opacity-40" />
              <div class="text-[13.5px] font-medium text-[var(--text-secondary)]">
                {{ status.running ? t("proxy.waitingTraffic") : t("proxy.notRunningHint") }}
              </div>
              <div class="text-[12px] max-w-xs leading-relaxed">
                {{ t("proxy.emptyTip") }}
              </div>
            </div>

            <div v-else :style="{ height: `${totalVirtualHeight}px`, position: 'relative' }">
              <div :style="{ transform: `translateY(${topOffsetPx}px)` }">
                <div
                  v-for="item in visibleItems"
                  :key="item.id"
                  class="px-2.5 flex items-center gap-2 border-b border-[var(--border-subtle)] cursor-pointer select-none transition-colors"
                  :style="{ height: `${ROW_HEIGHT}px` }"
                  :class="
                    selectedId === item.id
                      ? 'bg-[var(--accent-soft)]'
                      : 'hover:bg-[var(--bg-hover)]/70'
                  "
                  @click="selectExchange(item.id)"
                  @contextmenu="openContextMenu($event, item)"
                >
                  <!-- Status badge -->
                  <span
                    class="w-10 text-center py-0.5 rounded text-[11px] font-mono font-semibold shrink-0"
                    :class="statusBadgeClass(item.status, item.error)"
                  >
                    {{ item.status || "ERR" }}
                  </span>

                  <!-- Method -->
                  <span
                    class="w-11 text-[11px] font-mono font-bold shrink-0 truncate"
                    :class="methodColorClass(item.method)"
                  >
                    {{ item.method }}
                  </span>

                  <!-- Path + Host + Badges -->
                  <div class="flex-1 min-w-0">
                    <div class="flex items-center gap-1.5 min-w-0">
                      <span class="text-[12.5px] font-medium text-[var(--text-primary)] truncate font-mono">
                        {{ item.path }}
                      </span>
                      <span
                        v-if="item.hasRewrite || item.isMocked"
                        class="px-1 py-0 rounded text-[10px] font-semibold bg-[var(--warning)]/18 text-[var(--warning)] shrink-0"
                        :title="item.matchedRules.join(', ')"
                      >
                        {{ item.isMocked ? "Mock" : "⚡" }}
                      </span>
                      <span
                        v-if="item.resBodyState === 'spilled'"
                        class="px-1 py-0 rounded text-[10px] bg-[var(--bg-elevated)] text-[var(--text-muted)] shrink-0"
                        :title="t('proxy.spilledBadgeHint')"
                      >
                        Disk
                      </span>
                    </div>
                    <div class="flex items-center gap-1.5 text-[11px] text-[var(--text-muted)] min-w-0">
                      <span class="truncate">{{ item.host }}</span>
                      <span class="opacity-50">·</span>
                      <span class="truncate max-w-[110px] text-[var(--text-secondary)]">
                        {{ item.clientApp }}
                      </span>
                    </div>
                  </div>

                  <!-- Duration & Size -->
                  <div class="text-right shrink-0 text-[11px] font-mono text-[var(--text-muted)] leading-tight">
                    <div>{{ item.durationMs }}ms</div>
                    <div>{{ formatBytes(item.resSize) }}</div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>

        <!-- Drag Handle -->
        <div
          class="w-2 shrink-0 cursor-col-resize flex items-center justify-center group"
          @mousedown="startSplitDrag"
        >
          <div class="w-[2px] h-10 rounded-full bg-[var(--border-subtle)] group-hover:bg-[var(--accent)] transition-colors" />
        </div>

        <!-- Right: Detail Inspector -->
        <div
          class="panel-card flex-1 flex flex-col min-h-0 min-w-0 overflow-hidden"
        >
          <div
            v-if="!detail"
            class="h-full flex flex-col items-center justify-center text-[var(--text-muted)] text-[13px] gap-1.5"
          >
            <AppIcon name="search" :size="22" class="opacity-40" />
            <span>{{ loadingDetail ? t("common.loading") : t("proxy.selectToInspect") }}</span>
          </div>

          <template v-else>
            <!-- Summary Header + Action Buttons -->
            <div class="p-3 border-b border-[var(--border-subtle)] space-y-2 shrink-0">
              <div class="flex items-start justify-between gap-2">
                <div class="min-w-0 flex-1">
                  <div class="flex items-center gap-1.5 flex-wrap">
                    <span
                      class="px-1.5 py-0.5 rounded text-[11px] font-mono font-bold"
                      :class="statusBadgeClass(detail.summary.status, detail.summary.error)"
                    >
                      {{ detail.summary.status || "ERR" }}
                    </span>
                    <span
                      class="font-mono font-bold text-[12px]"
                      :class="methodColorClass(detail.summary.method)"
                    >
                      {{ detail.summary.method }}
                    </span>
                    <span class="text-[11.5px] font-mono text-[var(--text-muted)]">
                      {{ detail.summary.durationMs }}ms · {{ formatBytes(detail.summary.resSize) }} · {{ detail.summary.clientApp }}
                    </span>
                  </div>
                  <div class="mt-1 font-mono text-[12px] text-[var(--text-primary)] break-all selectable">
                    {{ detail.summary.url }}
                  </div>
                  <div
                    v-if="detail.summary.rewrittenUrl"
                    class="mt-0.5 font-mono text-[11.5px] text-[var(--warning)] break-all selectable"
                  >
                    ⚡ → {{ detail.summary.rewrittenUrl }}
                  </div>
                </div>
              </div>

              <div class="flex flex-wrap items-center gap-1.5">
                <AppButton size="xs" @click="openReplayFromDetail(true)">
                  <AppIcon name="send" :size="12" /> {{ t("proxy.replay") }}
                </AppButton>
                <AppButton size="xs" @click="handleCopyText(detail.curlCommand)">
                  <AppIcon name="copy" :size="12" /> cURL
                </AppButton>
                <AppButton
                  size="xs"
                  @click="openQuickRuleFromExchange(detail.summary, 'map_remote')"
                >
                  <AppIcon name="zap" :size="12" /> {{ t("proxy.toMapRemote") }}
                </AppButton>
                <AppButton
                  size="xs"
                  @click="openQuickRuleFromExchange(detail.summary, 'mock')"
                >
                  Mock
                </AppButton>
                <AppButton size="xs" variant="ghost" @click="handleSaveToNote">
                  <AppIcon name="note" :size="12" /> {{ t("proxy.toNote") }}
                </AppButton>
                <AppButton
                  v-if="appStore.settings.modules.qrcode"
                  size="xs"
                  variant="ghost"
                  :title="t('proxy.toQr')"
                  @click="handleSendUrlToQr"
                >
                  <AppIcon name="qrcode" :size="12" />
                </AppButton>
              </div>
            </div>

            <!-- Detail Tabs -->
            <div class="px-3 pt-2 border-b border-[var(--border-subtle)] flex items-center gap-1 shrink-0 overflow-x-auto">
              <button
                v-for="dt in ([
                  ['overview', t('proxy.dtOverview')],
                  ['reqHeaders', `${t('proxy.dtReqHeaders')} (${detail.reqHeaders.length})`],
                  ['reqBody', t('proxy.dtReqBody')],
                  ['resHeaders', `${t('proxy.dtResHeaders')} (${detail.resHeaders.length})`],
                  ['resBody', t('proxy.dtResBody')],
                  ...(detail.diff ? [['diff', t('proxy.dtDiff')]] : []),
                ] as Array<[DetailTab, string]>)"
                :key="dt[0]"
                type="button"
                class="px-2.5 py-1.5 text-[12px] font-medium border-b-2 transition-colors whitespace-nowrap cursor-pointer"
                :class="
                  detailTab === dt[0]
                    ? 'border-[var(--accent)] text-[var(--accent)]'
                    : 'border-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
                "
                @click="detailTab = dt[0]"
              >
                {{ dt[1] }}
              </button>
            </div>

            <!-- Detail Tab Content -->
            <div class="flex-1 overflow-y-auto p-3 min-h-0 text-[12.5px]">
              <!-- Overview -->
              <div v-if="detailTab === 'overview'" class="space-y-2 selectable">
                <div class="grid grid-cols-[110px_1fr] gap-y-1.5 gap-x-2 text-[12px]">
                  <span class="text-[var(--text-muted)]">URL</span>
                  <span class="font-mono break-all">{{ detail.summary.url }}</span>
                  <template v-if="detail.summary.rewrittenUrl">
                    <span class="text-[var(--text-muted)]">{{ t("proxy.rewrittenTo") }}</span>
                    <span class="font-mono text-[var(--warning)] break-all">{{ detail.summary.rewrittenUrl }}</span>
                  </template>
                  <span class="text-[var(--text-muted)]">Method / Status</span>
                  <span class="font-mono">{{ detail.summary.method }} · {{ detail.summary.status }}</span>
                  <span class="text-[var(--text-muted)]">Content-Type</span>
                  <span class="font-mono">{{ detail.summary.contentType || "-" }}</span>
                  <span class="text-[var(--text-muted)]">{{ t("proxy.clientApp") }}</span>
                  <span class="font-mono">{{ detail.summary.clientApp }} ({{ detail.summary.clientIp }})</span>
                  <span class="text-[var(--text-muted)]">{{ t("proxy.sizeAndTime") }}</span>
                  <span class="font-mono">
                    Req {{ formatBytes(detail.summary.reqSize) }} / Res {{ formatBytes(detail.summary.resSize) }} · {{ detail.summary.durationMs }}ms
                  </span>
                  <template v-if="detail.summary.matchedRules.length > 0">
                    <span class="text-[var(--text-muted)]">{{ t("proxy.matchedRules") }}</span>
                    <span class="text-[var(--warning)]">{{ detail.summary.matchedRules.join(", ") }}</span>
                  </template>
                  <template v-if="detail.summary.error">
                    <span class="text-[var(--text-muted)]">Error</span>
                    <span class="text-[var(--danger)] font-mono break-all">{{ detail.summary.error }}</span>
                  </template>
                </div>
              </div>

              <!-- Request Headers -->
              <div v-else-if="detailTab === 'reqHeaders'" class="space-y-1 font-mono text-[12px] selectable">
                <div
                  v-for="(h, i) in detail.reqHeaders"
                  :key="i"
                  class="grid grid-cols-[160px_1fr] gap-2 py-1 border-b border-[var(--border-subtle)]/60"
                >
                  <span class="text-[var(--accent)] break-all">{{ h.name }}</span>
                  <span class="text-[var(--text-primary)] break-all">{{ h.value }}</span>
                </div>
              </div>

              <!-- Response Headers -->
              <div v-else-if="detailTab === 'resHeaders'" class="space-y-1 font-mono text-[12px] selectable">
                <div
                  v-for="(h, i) in detail.resHeaders"
                  :key="i"
                  class="grid grid-cols-[160px_1fr] gap-2 py-1 border-b border-[var(--border-subtle)]/60"
                >
                  <span class="text-[var(--accent)] break-all">{{ h.name }}</span>
                  <span class="text-[var(--text-primary)] break-all">{{ h.value }}</span>
                </div>
              </div>

              <!-- Request / Response Body -->
              <div
                v-else-if="detailTab === 'reqBody' || detailTab === 'resBody'"
                class="h-full flex flex-col gap-2 min-h-0"
              >
                <template
                  v-for="bundle in [
                    detailTab === 'reqBody'
                      ? { side: 'request' as const, body: detail.reqBody, html: reqBodyHtml }
                      : { side: 'response' as const, body: detail.resBody, html: resBodyHtml },
                  ]"
                  :key="bundle.side"
                >
                  <!-- Empty -->
                  <div
                    v-if="bundle.body.state === 'empty'"
                    class="py-10 text-center text-[var(--text-muted)]"
                  >
                    {{ t("proxy.emptyBody") }}
                  </div>

                  <!-- Spilled large body not yet loaded into RAM/DOM -->
                  <div
                    v-else-if="bundle.body.state === 'spilled' && !bundle.body.text && !bundle.body.base64"
                    class="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3"
                  >
                    <div class="font-semibold text-[13.5px]">
                      {{ t("proxy.largeBodyCachedTitle", { size: formatBytes(bundle.body.totalBytes) }) }}
                    </div>
                    <p class="text-[12px] text-[var(--text-muted)] leading-relaxed">
                      {{
                        bundle.body.spillExpired
                          ? t("proxy.spillExpiredDesc")
                          : t("proxy.largeBodyCachedDesc")
                      }}
                    </p>
                    <div class="flex flex-wrap gap-2">
                      <AppButton
                        v-if="!bundle.body.spillExpired"
                        size="xs"
                        variant="primary"
                        :disabled="loadingBodySide === bundle.side"
                        @click="handleLoadBody(bundle.side, false)"
                      >
                        {{ t("proxy.loadPreviewBtn") }}
                      </AppButton>
                      <AppButton
                        v-if="!bundle.body.spillExpired"
                        size="xs"
                        :disabled="loadingBodySide === bundle.side"
                        @click="handleLoadBody(bundle.side, true)"
                      >
                        {{ t("proxy.loadFullBtn") }}
                      </AppButton>
                      <AppButton
                        v-if="!bundle.body.spillExpired"
                        size="xs"
                        @click="handleSaveBody(bundle.side)"
                      >
                        <AppIcon name="download" :size="12" /> {{ t("proxy.saveToDisk") }}
                      </AppButton>
                      <AppButton
                        v-if="bundle.body.spillExpired"
                        size="xs"
                        variant="primary"
                        @click="quickReplayForceCapture"
                      >
                        {{ t("proxy.replayForceCapture") }}
                      </AppButton>
                      <AppButton
                        size="xs"
                        variant="ghost"
                        @click="addFullCaptureForUrl(detail.summary.url, detail.summary.host)"
                      >
                        {{ t("proxy.alwaysCaptureEndpoint") }}
                      </AppButton>
                    </div>
                  </div>

                  <!-- Omitted or Evicted -->
                  <div
                    v-else-if="bundle.body.state === 'omitted' || bundle.body.state === 'evicted'"
                    class="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3"
                  >
                    <div class="font-semibold text-[13.5px]">
                      {{
                        bundle.body.state === "omitted"
                          ? t("proxy.omittedTitle", { size: formatBytes(bundle.body.totalBytes) })
                          : t("proxy.evictedTitle", { size: formatBytes(bundle.body.totalBytes) })
                      }}
                    </div>
                    <p class="text-[12px] text-[var(--text-muted)] leading-relaxed">
                      {{ t("proxy.omittedOrEvictedDesc") }}
                    </p>
                    <div class="flex flex-wrap gap-2">
                      <AppButton
                        size="xs"
                        variant="primary"
                        :disabled="replaying"
                        @click="quickReplayForceCapture"
                      >
                        <AppIcon name="send" :size="12" /> {{ t("proxy.replayForceCapture") }}
                      </AppButton>
                      <AppButton
                        size="xs"
                        @click="addFullCaptureForUrl(detail.summary.url, detail.summary.host)"
                      >
                        {{ t("proxy.alwaysCaptureEndpoint") }}
                      </AppButton>
                    </div>
                  </div>

                  <!-- Image Preview (with Lightbox integration) -->
                  <div
                    v-else-if="bundle.body.isImage && bundle.body.base64"
                    class="space-y-2.5"
                  >
                    <div class="flex items-center justify-between text-[12px] text-[var(--text-muted)]">
                      <span>{{ bundle.body.contentType }} · {{ formatBytes(bundle.body.totalBytes) }}</span>
                      <div class="flex items-center gap-1.5">
                        <AppButton size="xs" @click="openImageLightbox(bundle.body)">
                          {{ t("proxy.openLightbox") }}
                        </AppButton>
                        <AppButton size="xs" @click="handleSaveBody(bundle.side)">
                          <AppIcon name="download" :size="12" /> {{ t("proxy.saveToDisk") }}
                        </AppButton>
                      </div>
                    </div>
                    <div class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex justify-center">
                      <img
                        :src="imageDataUrl(bundle.body)"
                        class="max-h-72 max-w-full rounded-lg cursor-zoom-in object-contain"
                        @click="openImageLightbox(bundle.body)"
                      />
                    </div>
                  </div>

                  <!-- Text / JSON Body Viewer -->
                  <template v-else-if="bundle.body.text !== null">
                    <div class="flex flex-wrap items-center gap-1.5 shrink-0">
                      <div class="inline-flex rounded-lg bg-[var(--bg-elevated)] p-0.5 border border-[var(--border-subtle)]">
                        <button
                          type="button"
                          class="px-2 py-0.5 rounded text-[11.5px] cursor-pointer"
                          :class="
                            bodyViewMode === 'pretty'
                              ? 'bg-[var(--accent)] text-white'
                              : 'text-[var(--text-secondary)]'
                          "
                          @click="bodyViewMode = 'pretty'"
                        >
                          Pretty
                        </button>
                        <button
                          type="button"
                          class="px-2 py-0.5 rounded text-[11.5px] cursor-pointer"
                          :class="
                            bodyViewMode === 'raw'
                              ? 'bg-[var(--accent)] text-white'
                              : 'text-[var(--text-secondary)]'
                          "
                          @click="bodyViewMode = 'raw'"
                        >
                          Raw
                        </button>
                      </div>
                      <input
                        v-model="bodySearch"
                        type="text"
                        :placeholder="t('proxy.searchInBody')"
                        class="flex-1 min-w-[120px] h-7 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[11.5px] outline-none"
                      />
                      <AppButton
                        size="xs"
                        variant="ghost"
                        @click="handleCopyText(bundle.body.text || '')"
                      >
                        <AppIcon name="copy" :size="12" />
                      </AppButton>
                      <AppButton
                        size="xs"
                        variant="ghost"
                        @click="handleSaveBody(bundle.side)"
                      >
                        <AppIcon name="download" :size="12" />
                      </AppButton>
                    </div>

                    <div
                      v-if="bundle.body.truncated"
                      class="px-2.5 py-1.5 rounded-lg bg-[var(--warning)]/12 text-[var(--warning)] text-[11.5px] flex items-center justify-between gap-2 shrink-0"
                    >
                      <span>
                        {{
                          t("proxy.truncatedBanner", {
                            loaded: formatBytes(bundle.body.loadedBytes),
                            total: formatBytes(bundle.body.totalBytes),
                          })
                        }}
                      </span>
                      <AppButton size="xs" @click="handleLoadBody(bundle.side, true)">
                        {{ t("proxy.loadFullBtn") }}
                      </AppButton>
                    </div>

                    <pre
                      class="flex-1 overflow-auto p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12px] leading-relaxed whitespace-pre-wrap break-all selectable m-0"
                      v-html="bundle.html"
                    />
                  </template>

                  <!-- Generic Binary -->
                  <div
                    v-else
                    class="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5"
                  >
                    <div class="font-medium">
                      {{ t("proxy.binaryBodyTitle", { size: formatBytes(bundle.body.totalBytes) }) }}
                    </div>
                    <div class="text-[12px] text-[var(--text-muted)] font-mono">
                      {{ bundle.body.contentType || "application/octet-stream" }}
                    </div>
                    <AppButton size="xs" @click="handleSaveBody(bundle.side)">
                      <AppIcon name="download" :size="12" /> {{ t("proxy.saveToDisk") }}
                    </AppButton>
                  </div>
                </template>
              </div>

              <!-- Rewrite Diff Tab -->
              <div v-else-if="detailTab === 'diff' && detail.diff" class="space-y-3 selectable">
                <div class="p-2.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-1">
                  <div class="text-[11.5px] font-semibold text-[var(--text-muted)]">URL</div>
                  <div class="font-mono text-[11.5px] text-[var(--text-secondary)] break-all">
                    - {{ detail.diff.originalUrl }}
                  </div>
                  <div class="font-mono text-[11.5px] text-[var(--success)] break-all">
                    + {{ detail.diff.rewrittenUrl }}
                  </div>
                </div>
                <div class="p-2.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-1">
                  <div class="text-[11.5px] font-semibold text-[var(--text-muted)]">
                    {{ t("proxy.matchedRules") }}
                  </div>
                  <div class="flex flex-wrap gap-1.5">
                    <span
                      v-for="r in detail.diff.matchedRules"
                      :key="r"
                      class="px-2 py-0.5 rounded bg-[var(--warning)]/15 text-[var(--warning)] text-[11.5px] font-medium"
                    >
                      {{ r }}
                    </span>
                  </div>
                </div>
                <div class="grid grid-cols-1 md:grid-cols-2 gap-2.5">
                  <div class="p-2.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
                    <div class="text-[11.5px] font-semibold text-[var(--text-muted)] mb-1.5">
                      {{ t("proxy.origReqHeaders") }}
                    </div>
                    <div
                      v-for="(h, i) in detail.diff.originalReqHeaders"
                      :key="i"
                      class="font-mono text-[11px] py-0.5 break-all text-[var(--text-secondary)]"
                    >
                      <span class="text-[var(--text-muted)]">{{ h.name }}:</span> {{ h.value }}
                    </div>
                  </div>
                  <div class="p-2.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
                    <div class="text-[11.5px] font-semibold text-[var(--accent)] mb-1.5">
                      {{ t("proxy.rewrittenReqHeaders") }}
                    </div>
                    <div
                      v-for="(h, i) in detail.diff.rewrittenReqHeaders"
                      :key="i"
                      class="font-mono text-[11px] py-0.5 break-all"
                    >
                      <span class="text-[var(--accent)]">{{ h.name }}:</span> {{ h.value }}
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </template>
        </div>
      </div>
    </template>

    <!-- ==================== Rules Sub-View ==================== -->
    <ProxyRulesPane
      v-else-if="subView === 'rules'"
      class="flex-1 min-h-0"
      :groups="ruleGroups"
      :rules="rules"
      :selected-group-id="selectedGroupId"
      @select-group="selectedGroupId = $event"
      @create-group="handleCreateGroup"
      @toggle-group="handleToggleGroup"
      @delete-group="handleDeleteGroup"
      @create-rule="
        (gid) => {
          selectedGroupId = gid;
          editingRule = null;
          showRuleModal = true;
        }
      "
      @edit-rule="
        (r) => {
          editingRule = r;
          showRuleModal = true;
        }
      "
      @toggle-rule="handleToggleRule"
      @delete-rule="handleDeleteRule"
    />

    <!-- ==================== Filters (Allow/Block Lists) Sub-View ==================== -->
    <ProxyFilterPane
      v-else
      class="flex-1 min-h-0"
      :config="filterConfig"
      @save="handleSaveFilterConfig"
    />

    <!-- Context Menu -->
    <Teleport to="body">
      <div
        v-if="ctxMenu"
        class="fixed z-50 min-w-[190px] py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px]"
        style="box-shadow: var(--shadow-popover)"
        :style="{ left: `${ctxMenu.x}px`, top: `${ctxMenu.y}px` }"
        @click.stop
      >
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="
            openQuickRuleFromExchange(ctxMenu.item, 'map_remote');
            closeContextMenu();
          "
        >
          {{ t("proxy.ctxMapRemote") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="
            openQuickRuleFromExchange(ctxMenu.item, 'mock');
            closeContextMenu();
          "
        >
          {{ t("proxy.ctxMock") }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="quickCopyCurlFromCtx(ctxMenu.item)"
        >
          {{ t("proxy.ctxCopyCurl") }}
        </button>
        <div class="my-1 border-t border-[var(--border-subtle)]" />
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="quickFilterApp(ctxMenu.item.clientApp, 'whitelist')"
        >
          {{ t("proxy.ctxOnlyApp", { app: ctxMenu.item.clientApp }) }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="quickFilterApp(ctxMenu.item.clientApp, 'blacklist')"
        >
          {{ t("proxy.ctxIgnoreApp", { app: ctxMenu.item.clientApp }) }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="quickFilterHost(ctxMenu.item.host, 'whitelist')"
        >
          {{ t("proxy.ctxOnlyHost", { host: ctxMenu.item.host }) }}
        </button>
        <button
          type="button"
          class="w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="quickFilterHost(ctxMenu.item.host, 'blacklist')"
        >
          {{ t("proxy.ctxIgnoreHost", { host: ctxMenu.item.host }) }}
        </button>
      </div>
    </Teleport>

    <!-- Modals -->
    <ProxyCertModal
      :open="showCertModal"
      :status="status"
      @close="showCertModal = false"
      @updated="status = $event"
      @toggle-lan="handleToggleLan"
    />

    <ProxyRuleModal
      :open="showRuleModal"
      :rule="editingRule"
      :groups="ruleGroups"
      :default-group-id="selectedGroupId"
      @close="
        showRuleModal = false;
        editingRule = null;
      "
      @save="handleSaveRule"
    />

    <ProxyReplayModal
      :open="showReplayModal"
      :initial="replayDraft"
      :sending="replaying"
      @close="showReplayModal = false"
      @send="handleSendReplay"
    />
  </div>
</template>
