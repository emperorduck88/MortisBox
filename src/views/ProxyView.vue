<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { save as saveFileDialog } from "@tauri-apps/plugin-dialog";
import { api, safeListen } from "@/api/tauri";
import { useI18n } from "@/i18n";
import { useAppStore, type ProxyScrollAnchor } from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { formatBytes } from "@/utils/format";
import {
  highlightJsonHtml,
  highlightPlainSearch,
  tryFormatBody,
  tryFormatJson,
} from "@/utils/jsonHighlight";
import {
  createDefaultGlobalFault,
  createDefaultRuleFault,
  describeFaultBrief,
  formatDelayMsLabel,
  formatInjectedFaultLabel,
} from "@/utils/faultFormat";
import type {
  ImageEditRequest,
  ProxyBodyPayload,
  ProxyExchangeDetail,
  ProxyExchangeSummary,
  ProxyFaultConfig,
  ProxyFilterConfig,
  ProxyLanDeviceInfo,
  ProxyNavigatePayload,
  ProxyReplayRequest,
  ProxyRule,
  ProxyRuleGroup,
  ProxyStatus,
} from "@/types/models";
import type { PreviewMediaPayload } from "@/components/ui/MediaLightbox.vue";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import ProxyCertModal from "@/components/proxy/ProxyCertModal.vue";
import ProxyFaultModal from "@/components/proxy/ProxyFaultModal.vue";
import ProxyRuleModal from "@/components/proxy/ProxyRuleModal.vue";
import ProxyReplayModal from "@/components/proxy/ProxyReplayModal.vue";
import ProxyRulesPane from "@/components/proxy/ProxyRulesPane.vue";
import ProxyFilterPane from "@/components/proxy/ProxyFilterPane.vue";

const emit = defineEmits<{
  preview: [media: PreviewMediaPayload];
  editImage: [req: ImageEditRequest];
}>();

const appStore = useAppStore();
const toast = useToastStore();
const { t } = useI18n();

type SubView = "traffic" | "rules" | "filters";
type TypeFilter = "all" | "api" | "asset" | "image" | "error";
type DetailTab = "overview" | "reqHeaders" | "reqBody" | "resHeaders" | "resBody" | "diff";

type VirtualRow =
  | {
      kind: "group";
      key: string;
      host: string;
      count: number;
      rewriteCount: number;
      errorCount: number;
      latestApp: string;
      collapsed: boolean;
    }
  | {
      kind: "item";
      key: string;
      item: ProxyExchangeSummary;
      grouped: boolean;
    };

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

const portText = ref<string>(String(appStore.settings.proxy.port || 8888));
const togglingProxy = ref(false);
const togglingSysProxy = ref(false);

// Traffic list & selection
const exchanges = ref<ProxyExchangeSummary[]>([]);
const selectedId = ref<string | null>(null);
const detail = ref<ProxyExchangeDetail | null>(null);
const detailTab = ref<DetailTab>("resBody");
const loadingDetail = ref(false);
const loadingBodySide = ref<"request" | "response" | null>(null);

// Filters & Grouping
const searchQuery = ref("");
const backendSearchIds = ref<Set<string> | null>(null);
const searchingBackend = ref(false);
let searchDebounceTimer: ReturnType<typeof setTimeout> | null = null;
const typeFilter = ref<TypeFilter>("all");
const groupByHost = ref(true);
const collapsedHosts = ref<Set<string>>(new Set());

// Unified Detail Find Bar (Ctrl+F across Overview / Headers / Bodies / Diff)
const showFindBar = ref(false);
const detailFindQuery = ref("");
const findInputRef = ref<HTMLInputElement | null>(null);
const detailContentRef = ref<HTMLElement | null>(null);
const findTotal = ref(0);
const findIndex = ref(0);
const bodyViewMode = ref<"pretty" | "raw">("pretty");
const expandNestedJson = ref(true);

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
const hasActiveFilter = computed(
  () =>
    (filterConfig.value.appMode !== "all" && filterConfig.value.appList.length > 0) ||
    (filterConfig.value.urlMode !== "all" && filterConfig.value.urlList.length > 0)
);
const activeWhitelistApps = computed(() =>
  filterConfig.value.appMode === "whitelist" ? filterConfig.value.appList : []
);
const lanDevicesByIp = ref<Record<string, ProxyLanDeviceInfo>>({});
const filterHighlightApps = ref<string[]>([]);

function formatClientAppLabel(clientApp: string, clientIp?: string): string {
  const dev = clientIp ? lanDevicesByIp.value[clientIp] : undefined;
  if (dev?.deviceLabel) {
    return `${clientApp} · ${dev.deviceLabel}`;
  }
  return clientApp;
}

async function restoreAllAppsFilter() {
  const next: ProxyFilterConfig = JSON.parse(JSON.stringify(filterConfig.value));
  next.appMode = "all";
  next.appList = [];
  await handleSaveFilterConfig(next);
}

function consumeProxyNav(payload: ProxyNavigatePayload | null) {
  if (!payload) return;
  subView.value = payload.subView === "filters" ? "filters" : "traffic";
  if (payload.subView === "filters" && payload.highlightApps?.length) {
    filterHighlightApps.value = [...payload.highlightApps];
  } else {
    filterHighlightApps.value = [];
  }
  if (payload.subView === "traffic") {
    void api.proxyGetFilterConfig().then((cfg) => {
      if (cfg) filterConfig.value = cfg;
    }).catch(() => {});
  }
}

// Global Delay / Fault Injection
const faultConfig = ref<ProxyFaultConfig>(createDefaultGlobalFault());
const faultActiveSummary = computed(() => {
  if (!faultConfig.value.enabled) return "";
  return (
    describeFaultBrief(faultConfig.value, {
      timeout: t("proxy.faultModeTimeout"),
      reset: t("proxy.faultModeReset"),
    }) || t("proxy.faultEnabledShort")
  );
});

// Modals
const showCertModal = ref(false);
const showFaultModal = ref(false);
const showRuleModal = ref(false);
const editingRule = ref<ProxyRule | null>(null);
const showReplayModal = ref(false);
const replayDraft = ref<ProxyReplayRequest | null>(null);
const replaying = ref(false);

// Context menu
const ctxMenu = ref<{ x: number; y: number; item: ProxyExchangeSummary } | null>(null);
const ctxMenuRef = ref<HTMLElement | null>(null);

// Resizable split pane
const splitRatio = ref(0.46);
const splitContainerRef = ref<HTMLElement | null>(null);
let draggingSplit = false;

// Zero-dependency fixed-row-height virtual scrolling
const ROW_HEIGHT = 38;
const OVERSCAN = 10;
const listScrollRef = ref<HTMLElement | null>(null);
const scrollTop = ref(0);
const viewportHeight = ref(500);
let resizeObserver: ResizeObserver | null = null;

// Four-border flash highlight for newly arriving requests (or their collapsed domain group)
const flashingIds = ref<Set<string>>(new Set());
const flashingHosts = ref<Set<string>>(new Set());
const flashTimers = new Map<string, ReturnType<typeof setTimeout>>();

const showProcessName = computed(() => appStore.settings.proxy.showProcessName === true);

let unlistenBatch: (() => void) | null = null;
let unlistenUpdated: (() => void) | null = null;
let unlistenStatus: (() => void) | null = null;
let unlistenFault: (() => void) | null = null;
let unlistenRules: (() => void) | null = null;
let unlistenCleared: (() => void) | null = null;
let unlistenFilter: (() => void) | null = null;
let unlistenLanDevice: (() => void) | null = null;

function triggerFlashForBatch(batch: ProxyExchangeSummary[]) {
  const nextIds = new Set(flashingIds.value);
  const nextHosts = new Set(flashingHosts.value);
  const newItemKeys: string[] = [];
  const newHostKeys: string[] = [];

  for (const item of batch) {
    const host = item.host || "(unknown)";
    if (groupByHost.value && collapsedHosts.value.has(host)) {
      nextHosts.add(host);
      newHostKeys.push(host);
    } else {
      nextIds.add(item.id);
      newItemKeys.push(item.id);
    }
  }

  flashingIds.value = nextIds;
  flashingHosts.value = nextHosts;

  for (const id of newItemKeys) {
    const tKey = `id:${id}`;
    const prev = flashTimers.get(tKey);
    if (prev) clearTimeout(prev);
    flashTimers.set(
      tKey,
      setTimeout(() => {
        const s = new Set(flashingIds.value);
        s.delete(id);
        flashingIds.value = s;
        flashTimers.delete(tKey);
      }, 1700)
    );
  }

  for (const host of newHostKeys) {
    const tKey = `host:${host}`;
    const prev = flashTimers.get(tKey);
    if (prev) clearTimeout(prev);
    flashTimers.set(
      tKey,
      setTimeout(() => {
        const s = new Set(flashingHosts.value);
        s.delete(host);
        flashingHosts.value = s;
        flashTimers.delete(tKey);
      }, 1700)
    );
  }
}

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
  const fullTextSet = backendSearchIds.value;
  const result: ProxyExchangeSummary[] = [];
  for (let i = 0; i < exchanges.value.length; i++) {
    const item = exchanges.value[i];
    if (tf === "error") {
      if (!item.error && item.status > 0 && item.status < 400) continue;
    } else if (tf !== "all") {
      if (classifyExchange(item) !== tf) continue;
    }
    if (q) {
      const hay = `${item.method} ${item.status} ${item.url} ${item.clientApp} ${item.matchedRules.join(" ")}`.toLowerCase();
      const summaryMatch = hay.includes(q);
      const backendMatch = fullTextSet ? fullTextSet.has(item.id) : false;
      if (!summaryMatch && !backendMatch) continue;
    }
    result.push(item);
  }
  return result;
});

function scheduleBackendSearch(q: string) {
  if (searchDebounceTimer) {
    clearTimeout(searchDebounceTimer);
    searchDebounceTimer = null;
  }
  const trimmed = q.trim();
  if (!trimmed) {
    backendSearchIds.value = null;
    searchingBackend.value = false;
    return;
  }
  searchingBackend.value = true;
  searchDebounceTimer = setTimeout(async () => {
    try {
      const ids = await api.proxySearchExchanges(trimmed);
      if (searchQuery.value.trim() === trimmed) {
        backendSearchIds.value = new Set(ids);
      }
    } catch {
      // ignore in browser preview
    } finally {
      if (searchQuery.value.trim() === trimmed) {
        searchingBackend.value = false;
      }
    }
  }, 180);
}

watch(searchQuery, (q) => {
  scheduleBackendSearch(q);
});

const allHostsInView = computed(() => {
  const seen = new Set<string>();
  const order: string[] = [];
  for (const item of filteredExchanges.value) {
    const h = item.host || "(unknown)";
    if (!seen.has(h)) {
      seen.add(h);
      order.push(h);
    }
  }
  return order;
});

const allCollapsed = computed(
  () =>
    allHostsInView.value.length > 0 &&
    allHostsInView.value.every((h) => collapsedHosts.value.has(h))
);

const virtualRows = computed<VirtualRow[]>(() => {
  const list = filteredExchanges.value;
  if (!groupByHost.value) {
    return list.map((item) => ({
      kind: "item",
      key: item.id,
      item,
      grouped: false,
    }));
  }

  const map = new Map<
    string,
    {
      items: ProxyExchangeSummary[];
      rewriteCount: number;
      errorCount: number;
      latestApp: string;
    }
  >();

  for (const item of list) {
    const host = item.host || "(unknown)";
    let g = map.get(host);
    if (!g) {
      g = { items: [], rewriteCount: 0, errorCount: 0, latestApp: item.clientApp };
      map.set(host, g);
    }
    g.items.push(item);
    g.latestApp = item.clientApp;
    if (item.hasRewrite || item.isMocked || item.matchedRules.length > 0) {
      g.rewriteCount += 1;
    }
    if (item.error || item.status === 0 || item.status >= 400) {
      g.errorCount += 1;
    }
  }

  const rows: VirtualRow[] = [];
  for (const [host, g] of map.entries()) {
    const collapsed = collapsedHosts.value.has(host);
    rows.push({
      kind: "group",
      key: `grp:${host}`,
      host,
      count: g.items.length,
      rewriteCount: g.rewriteCount,
      errorCount: g.errorCount,
      latestApp: g.latestApp,
      collapsed,
    });
    if (!collapsed) {
      for (const item of g.items) {
        rows.push({
          kind: "item",
          key: item.id,
          item,
          grouped: true,
        });
      }
    }
  }
  return rows;
});

const totalVirtualHeight = computed(() => virtualRows.value.length * ROW_HEIGHT);
const startIndex = computed(() => {
  const clampedTop = Math.min(
    scrollTop.value,
    Math.max(0, totalVirtualHeight.value - viewportHeight.value)
  );
  return Math.max(0, Math.floor(clampedTop / ROW_HEIGHT) - OVERSCAN);
});
const endIndex = computed(() => {
  const clampedTop = Math.min(
    scrollTop.value,
    Math.max(0, totalVirtualHeight.value - viewportHeight.value)
  );
  return Math.min(
    virtualRows.value.length,
    Math.ceil((clampedTop + viewportHeight.value) / ROW_HEIGHT) + OVERSCAN
  );
});
const visibleRows = computed(() =>
  virtualRows.value.slice(startIndex.value, endIndex.value)
);
const topOffsetPx = computed(() => startIndex.value * ROW_HEIGHT);

function toggleHostCollapse(host: string) {
  const next = new Set(collapsedHosts.value);
  if (next.has(host)) next.delete(host);
  else next.add(host);
  collapsedHosts.value = next;
}

function toggleCollapseAll() {
  if (allCollapsed.value) {
    collapsedHosts.value = new Set();
  } else {
    collapsedHosts.value = new Set(allHostsInView.value);
  }
}

function handleListScroll(e: Event) {
  const el = e.target as HTMLElement;
  scrollTop.value = el.scrollTop;
}

function captureScrollAnchor(): ProxyScrollAnchor | null {
  const top = listScrollRef.value?.scrollTop ?? 0;
  if (top <= 0) return null;
  const index = Math.floor(top / ROW_HEIGHT);
  const key = virtualRows.value[index]?.key;
  return key ? { key, offset: top - index * ROW_HEIGHT } : null;
}

function restoreScrollAnchor(anchor: ProxyScrollAnchor) {
  const el = listScrollRef.value;
  if (!el) return;
  const index = virtualRows.value.findIndex(row => row.key === anchor.key);
  if (index < 0) return;
  const top = index * ROW_HEIGHT + anchor.offset;
  if (Math.abs(el.scrollTop - top) > 1) {
    el.scrollTop = top;
    scrollTop.value = el.scrollTop;
  }
}

function clampScrollPosition() {
  const el = listScrollRef.value;
  if (!el) return;
  const maxScroll = Math.max(0, totalVirtualHeight.value - viewportHeight.value);
  if (scrollTop.value > maxScroll) {
    el.scrollTop = maxScroll;
    scrollTop.value = maxScroll;
  }
}

watch([searchQuery, typeFilter, groupByHost, collapsedHosts], () => {
  requestAnimationFrame(clampScrollPosition);
});

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function formatClockTime(ts: number): string {
  if (!ts) return "-";
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return "-";
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
}

function formatFullTimestamp(ts: number): string {
  if (!ts) return "-";
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return "-";
  const ms = String(d.getMilliseconds()).padStart(3, "0");
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}.${ms}`;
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

function rewriteBadgeText(item: ProxyExchangeSummary): string {
  if (item.injectedFault) {
    const label = formatInjectedFaultLabel(item.injectedFault, {
      timeout: t("proxy.faultModeTimeout"),
      reset: t("proxy.faultModeReset"),
    });
    return t("proxy.badgeFault", { fault: label });
  }
  if (item.isMocked) return "Mock";
  if (item.rewrittenUrl) return t("proxy.badgeForwarded");
  if ((item.addedDelayMs ?? 0) > 0) {
    return `+${formatDelayMsLabel(item.addedDelayMs ?? 0)}`;
  }
  return t("proxy.badgeRewritten");
}

function faultRowBadgeText(item: ProxyExchangeSummary): string | null {
  if (item.injectedFault) {
    const label = formatInjectedFaultLabel(item.injectedFault, {
      timeout: t("proxy.faultModeTimeout"),
      reset: t("proxy.faultModeReset"),
    });
    return t("proxy.badgeFault", { fault: label });
  }
  if ((item.addedDelayMs ?? 0) > 0) {
    return `+${formatDelayMsLabel(item.addedDelayMs ?? 0)}`;
  }
  return null;
}

function renderBodyFormatted(payload: ProxyBodyPayload | undefined): {
  html: string;
  hasNestedExpanded: boolean;
  decodedForm: boolean;
} {
  if (!payload || !payload.text) {
    return { html: "", hasNestedExpanded: false, decodedForm: false };
  }
  if (bodyViewMode.value === "pretty") {
    const res = tryFormatBody(
      payload.text,
      payload.contentType,
      expandNestedJson.value
    );
    if (res.isJson) {
      return {
        html: highlightJsonHtml(res.formatted, detailFindQuery.value),
        hasNestedExpanded: res.hasNestedExpanded,
        decodedForm: res.decodedForm,
      };
    }
  }
  return {
    html: highlightPlainSearch(payload.text, detailFindQuery.value),
    hasNestedExpanded: false,
    decodedForm: false,
  };
}

function hl(text: string): string {
  return highlightPlainSearch(text || "", detailFindQuery.value);
}

function syncFindHighlights(resetToFirst = false) {
  void nextTick(() => {
    const container = detailContentRef.value;
    if (!container) {
      findTotal.value = 0;
      findIndex.value = 0;
      return;
    }
    const marks = Array.from(
      container.querySelectorAll<HTMLElement>("mark.proxy-find-hit")
    );
    findTotal.value = marks.length;
    if (marks.length === 0) {
      findIndex.value = 0;
      return;
    }
    let nextIdx = resetToFirst ? 0 : findIndex.value;
    if (nextIdx >= marks.length) nextIdx = 0;
    if (nextIdx < 0) nextIdx = marks.length - 1;
    findIndex.value = nextIdx;
    marks.forEach((m, i) => {
      m.classList.toggle("proxy-find-active", i === nextIdx);
    });
    marks[nextIdx]?.scrollIntoView({ block: "center", behavior: "smooth" });
  });
}

function jumpFind(delta: 1 | -1) {
  if (findTotal.value === 0) return;
  findIndex.value = (findIndex.value + delta + findTotal.value) % findTotal.value;
  syncFindHighlights(false);
}

function openFindBar() {
  showFindBar.value = true;
  void nextTick(() => {
    findInputRef.value?.focus();
    findInputRef.value?.select();
  });
}

function closeFindBar() {
  showFindBar.value = false;
  detailFindQuery.value = "";
  findTotal.value = 0;
  findIndex.value = 0;
}

watch([detailFindQuery, detailTab, bodyViewMode, expandNestedJson, detail], () => {
  if (detailFindQuery.value.trim()) {
    syncFindHighlights(true);
  } else {
    findTotal.value = 0;
    findIndex.value = 0;
  }
});

function onGlobalKeyDown(ev: KeyboardEvent) {
  if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "f") {
    if (subView.value === "traffic" && detail.value) {
      ev.preventDefault();
      openFindBar();
    }
  } else if (ev.key === "Escape" && showFindBar.value) {
    ev.preventDefault();
    closeFindBar();
  }
}

const reqBodyView = computed(() => renderBodyFormatted(detail.value?.reqBody));
const resBodyView = computed(() => renderBodyFormatted(detail.value?.resBody));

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

function editProxyImage(payload: ProxyBodyPayload | undefined) {
  const src = imageDataUrl(payload);
  if (!src) return;
  emit("editImage", {
    relPath: src,
    title: detail.value?.summary.path || "Image",
  });
}

async function refreshAllMeta() {
  try {
    const [st, list, groups, allRules, fCfg, faultCfg, lanDevs] = await Promise.all([
      api.proxyGetStatus(),
      api.proxyListExchanges(),
      api.proxyListRuleGroups(),
      api.proxyListRules(),
      api.proxyGetFilterConfig(),
      api.proxyGetFaultConfig(),
      api.proxyListLanDevices(),
    ]);
    status.value = st;
    portText.value = String(st.port);
    exchanges.value = list;
    const anchor = appStore.proxyScrollAnchor;
    if (anchor) void nextTick(() => restoreScrollAnchor(anchor));
    ruleGroups.value = groups;
    if (!groups.some((g) => g.id === selectedGroupId.value) && groups[0]) {
      selectedGroupId.value = groups[0].id;
    }
    rules.value = allRules;
    filterConfig.value = fCfg;
    faultConfig.value = faultCfg;
    const map: Record<string, ProxyLanDeviceInfo> = {};
    for (const d of lanDevs || []) {
      map[d.ip] = d;
    }
    lanDevicesByIp.value = map;
    // Restore previously selected exchange when returning from another tab (e.g. QR Code)
    if (
      appStore.proxySelectedId &&
      list.some((x) => x.id === appStore.proxySelectedId)
    ) {
      await selectExchange(appStore.proxySelectedId);
    }
  } catch {
    // browser preview fallback
  }
}

async function selectExchange(id: string) {
  selectedId.value = id;
  appStore.proxySelectedId = id;
  loadingDetail.value = true;
  try {
    detail.value = await api.proxyGetExchangeDetail(id);
  } catch {
    detail.value = null;
  } finally {
    loadingDetail.value = false;
  }
}

function onPortInput(ev: Event) {
  const digits = (ev.target as HTMLInputElement).value.replace(/\D/g, "").slice(0, 5);
  portText.value = digits;
}

async function handleToggleProxy() {
  togglingProxy.value = true;
  try {
    if (status.value.running) {
      status.value = await api.proxyStop();
      toast.info(t("proxy.stoppedToast"));
    } else {
      const parsed = parseInt(portText.value, 10);
      const p = Number.isFinite(parsed)
        ? Math.min(65535, Math.max(1024, parsed))
        : 8888;
      portText.value = String(p);
      status.value = await api.proxyStart({ port: p });
      if (!status.value.caTrusted) {
        toast.info(t("proxy.startedNoCaToast", { port: status.value.port }));
      } else {
        toast.success(t("proxy.startedToast", { port: status.value.port }));
      }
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
    collapsedHosts.value = new Set();
    selectedId.value = null;
    appStore.proxySelectedId = null;
    appStore.proxyScrollAnchor = null;
    detail.value = null;
    scrollTop.value = 0;
    backendSearchIds.value = null;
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

function buildExchangeNoteText(d: ProxyExchangeDetail): string {
  const s = d.summary;
  const lines: string[] = [];
  lines.push(`URL: ${s.url}`);
  if (s.rewrittenUrl) {
    lines.push(`Rewritten -> ${s.rewrittenUrl}`);
  }
  lines.push(`Status: ${s.status} | Duration: ${s.durationMs}ms | App: ${s.clientApp}`);
  lines.push("");
  lines.push("cURL:");
  lines.push(d.curlCommand);
  if (d.reqBody.text) {
    lines.push("");
    lines.push("Request Body:");
    lines.push(d.reqBody.text.slice(0, 4000));
  }
  if (d.resBody.text) {
    lines.push("");
    lines.push("Response Body:");
    lines.push(d.resBody.text.slice(0, 8000));
  }
  return lines.join("\n");
}

async function handleCopyNoteSummary() {
  if (!detail.value) return;
  await handleCopyText(buildExchangeNoteText(detail.value));
}

function handleSendUrlToQr() {
  if (!detail.value) return;
  appStore.proxySelectedId = detail.value.summary.id;
  appStore.openQrWithUrl(detail.value.summary.url, "proxy");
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

async function resolveReplayBodyText(d: ProxyExchangeDetail): Promise<string> {
  const rb = d.reqBody;
  if (rb.state === "empty") return "";
  if (rb.text !== null && !rb.truncated) return rb.text;

  if ((rb.state === "spilled" && !rb.spillExpired) || (rb.state === "inline" && rb.truncated)) {
    const loaded = await api.proxyLoadBody(d.summary.id, "request", true);
    if (loaded.text !== null) return loaded.text;
    toast.warning(
      loaded.isBinary
        ? t("proxy.replayBinaryBodyWarning")
        : t("proxy.replayBodyUnavailable")
    );
    return "";
  }

  if (rb.isBinary) {
    toast.warning(t("proxy.replayBinaryBodyWarning"));
  } else {
    toast.warning(t("proxy.replayBodyUnavailable"));
  }
  return "";
}

async function openReplayFromDetail(forceFull = true) {
  if (!detail.value) {
    replayDraft.value = null;
    showReplayModal.value = true;
    return;
  }
  try {
    const d = detail.value;
    const bodyText = await resolveReplayBodyText(d);
    replayDraft.value = {
      method: d.summary.method,
      url: d.summary.url,
      headers: d.reqHeaders.map((h) => ({ ...h })),
      bodyText,
      forceFullCapture: forceFull,
      skipTlsVerify: false,
    };
    showReplayModal.value = true;
  } catch (err) {
    toast.error(String(err));
  }
}

async function openReplayFromExchange(item: ProxyExchangeSummary) {
  closeContextMenu();
  try {
    const d =
      detail.value?.summary.id === item.id
        ? detail.value
        : await api.proxyGetExchangeDetail(item.id);
    const bodyText = await resolveReplayBodyText(d);
    replayDraft.value = {
      method: d.summary.method,
      url: d.summary.url,
      headers: d.reqHeaders.map((h) => ({ ...h })),
      bodyText,
      forceFullCapture: true,
      skipTlsVerify: false,
    };
    showReplayModal.value = true;
  } catch (err) {
    toast.error(String(err));
  }
}

async function quickReplayForceCapture() {
  if (!detail.value) return;
  const method = detail.value.summary.method.toUpperCase();
  if (method !== "GET" && method !== "HEAD" && method !== "OPTIONS") {
    await openReplayFromDetail(true);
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

async function openQuickRuleFromExchange(
  item: ProxyExchangeSummary,
  mode: "remote" | "local" | "fault"
) {
  closeContextMenu();
  const originAndPath = `${item.scheme}://${item.host}${item.path.split("?")[0]}`;
  let mockBody = '{\n  "code": 0,\n  "data": {}\n}';
  if (mode === "local") {
    try {
      const d =
        detail.value?.summary.id === item.id
          ? detail.value
          : await api.proxyGetExchangeDetail(item.id);
      if (d.resBody.text) {
        const { formatted, isJson } = tryFormatJson(d.resBody.text);
        mockBody = isJson ? formatted : d.resBody.text;
      }
    } catch {
      // fallback to default template
    }
  }
  const basePath = item.path.split("?")[0];
  editingRule.value = {
    id: "",
    groupId: selectedGroupId.value || ruleGroups.value[0]?.id || "default",
    name:
      mode === "remote"
        ? `Map Remote ${basePath}`
        : mode === "local"
        ? `Map Local ${basePath}`
        : `${t("proxy.kind.fault")} ${basePath}`,
    enabled: true,
    sortOrder: rules.value.length,
    matchPattern: mode === "remote" ? `${originAndPath}*` : originAndPath,
    matchType: "wildcard",
    methods: [],
    ruleKind: mode === "remote" ? "map_remote" : mode === "local" ? "mock" : "fault",
    mapRemoteUrl: mode === "remote" ? "http://127.0.0.1:3000" : "",
    rewriteHost: true,
    rewriteCookie: true,
    autoCors: mode !== "fault",
    skipTlsVerify: false,
    headerOps: [],
    mockStatus: item.status || 200,
    mockContentType: item.contentType || "application/json; charset=utf-8",
    mockBody,
    mapLocalPath: "",
    fault:
      mode === "fault"
        ? {
            ...createDefaultRuleFault(),
            enabled: true,
            delaySec: 1,
          }
        : null,
    createdAt: 0,
    updatedAt: 0,
  };
  showRuleModal.value = true;
}

async function handleSaveFaultConfig(next: ProxyFaultConfig) {
  try {
    faultConfig.value = await api.proxySaveFaultConfig(next);
    showFaultModal.value = false;
    toast.success(
      faultConfig.value.enabled
        ? t("proxy.faultSavedOnToast")
        : t("proxy.faultSavedOffToast")
    );
  } catch (err) {
    toast.error(String(err));
  }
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

// Context menu actions
function openContextMenu(ev: MouseEvent, item: ProxyExchangeSummary) {
  ev.preventDefault();
  const estW = 220;
  const estH = 290;
  const pad = 10;
  const initX =
    ev.clientX + estW > window.innerWidth - pad
      ? Math.max(pad, window.innerWidth - estW - pad)
      : ev.clientX;
  const initY =
    ev.clientY + estH > window.innerHeight - pad
      ? Math.max(pad, ev.clientY - estH)
      : ev.clientY;
  ctxMenu.value = { x: initX, y: initY, item };

  // Refine with exact rendered menu dimensions so bottom/right clicks never clip
  const clickX = ev.clientX;
  const clickY = ev.clientY;
  void nextTick(() => {
    const el = ctxMenuRef.value;
    if (!el || !ctxMenu.value) return;
    const rect = el.getBoundingClientRect();
    let x = clickX;
    let y = clickY;
    if (x + rect.width > window.innerWidth - pad) {
      x = Math.max(pad, window.innerWidth - rect.width - pad);
    }
    if (y + rect.height > window.innerHeight - pad) {
      y = Math.max(pad, clickY - rect.height);
      if (y + rect.height > window.innerHeight - pad) {
        y = Math.max(pad, window.innerHeight - rect.height - pad);
      }
    }
    ctxMenu.value = { ...ctxMenu.value, x, y };
  });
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
        clampScrollPosition();
      }
    });
  }
});

watch(
  () => appStore.pendingProxyNavSeq,
  () => {
    if (appStore.pendingProxyNav) {
      const payload = appStore.pendingProxyNav;
      appStore.pendingProxyNav = null;
      consumeProxyNav(payload);
    }
  }
);

onMounted(async () => {
  await refreshAllMeta();

  // Consume any pending navigation set before MainWindow/ProxyView mounted (e.g. cold rebuild from tray)
  if (appStore.pendingProxyNav) {
    const payload = appStore.pendingProxyNav;
    appStore.pendingProxyNav = null;
    consumeProxyNav(payload);
  } else {
    try {
      const backendNav = await api.proxyTakePendingNav();
      if (backendNav) consumeProxyNav(backendNav);
    } catch {
      // ignore in browser preview
    }
  }

  unlistenBatch = await safeListen<ProxyExchangeSummary[]>(
    "proxy-exchanges-batch",
    (batch) => {
      if (!batch || batch.length === 0) return;
      const anchor = captureScrollAnchor();

      const maxCap = Math.max(100, appStore.settings.proxy.maxItems || 2000);
      const merged = exchanges.value.concat(batch);
      if (merged.length > maxCap) {
        exchanges.value = merged.slice(merged.length - maxCap);
      } else {
        exchanges.value = merged;
      }
      status.value.capturedCount = exchanges.value.length;
      triggerFlashForBatch(batch);

      if (searchQuery.value.trim()) {
        scheduleBackendSearch(searchQuery.value);
      }

      if (anchor) void nextTick(() => restoreScrollAnchor(anchor));
    }
  );

  unlistenUpdated = await safeListen<ProxyExchangeSummary>(
    "proxy-exchange-updated",
    (updated) => {
      if (!updated) return;
      const idx = exchanges.value.findIndex((x) => x.id === updated.id);
      if (idx >= 0) {
        exchanges.value[idx] = updated;
      }
      // If user is inspecting this streaming (SSE) exchange, refresh detail live
      if (selectedId.value === updated.id) {
        api
          .proxyGetExchangeDetail(updated.id)
          .then((d) => {
            if (selectedId.value === updated.id) {
              detail.value = d;
            }
          })
          .catch(() => {});
      }
    }
  );

  unlistenStatus = await safeListen<ProxyStatus>("proxy-status-changed", (st) => {
    status.value = st;
  });

  unlistenFault = await safeListen<ProxyFaultConfig>("proxy-fault-changed", (cfg) => {
    if (cfg) faultConfig.value = cfg;
  });

  unlistenRules = await safeListen("proxy-rules-changed", () => {
    void Promise.all([api.proxyListRuleGroups(), api.proxyListRules()])
      .then(([groups, allRules]) => {
        ruleGroups.value = groups;
        if (!groups.some((g) => g.id === selectedGroupId.value) && groups[0]) {
          selectedGroupId.value = groups[0].id;
        }
        rules.value = allRules;
      })
      .catch(() => {});
  });

  unlistenCleared = await safeListen("proxy-exchanges-cleared", () => {
    exchanges.value = [];
    selectedId.value = null;
    appStore.proxySelectedId = null;
    appStore.proxyScrollAnchor = null;
    detail.value = null;
    status.value.capturedCount = 0;
  });

  unlistenFilter = await safeListen<ProxyFilterConfig>("proxy-filter-changed", (cfg) => {
    if (cfg) filterConfig.value = cfg;
  });

  unlistenLanDevice = await safeListen<ProxyLanDeviceInfo>(
    "proxy-lan-device-updated",
    (dev) => {
      if (dev?.ip) {
        lanDevicesByIp.value = {
          ...lanDevicesByIp.value,
          [dev.ip]: dev,
        };
      }
    }
  );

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
  window.addEventListener("keydown", onGlobalKeyDown);
});

onBeforeUnmount(() => {
  if (listScrollRef.value) appStore.proxyScrollAnchor = captureScrollAnchor();
  unlistenBatch?.();
  unlistenUpdated?.();
  unlistenStatus?.();
  unlistenFault?.();
  unlistenRules?.();
  unlistenCleared?.();
  unlistenFilter?.();
  unlistenLanDevice?.();
  resizeObserver?.disconnect();
  if (searchDebounceTimer) clearTimeout(searchDebounceTimer);
  for (const timer of flashTimers.values()) clearTimeout(timer);
  flashTimers.clear();
  window.removeEventListener("mousemove", onWindowMouseMove);
  window.removeEventListener("mouseup", onWindowMouseUp);
  window.removeEventListener("click", closeContextMenu);
  window.removeEventListener("keydown", onGlobalKeyDown);
});
</script>

<template>
  <div class="proxy-view h-full flex flex-col gap-2 min-h-0">
    <!-- Compact Single-Line Top Control Bar -->
    <div class="panel-card px-2.5 py-1.5 flex items-center justify-between gap-2 shrink-0 overflow-x-auto">
      <div class="flex items-center gap-1.5 shrink-0">
        <!-- Start / Stop Proxy -->
        <AppButton
          size="xs"
          :variant="status.running ? 'danger' : 'primary'"
          :disabled="togglingProxy"
          class="whitespace-nowrap shrink-0"
          @click="handleToggleProxy"
        >
          <AppIcon :name="status.running ? 'stop' : 'play'" :size="12" />
          {{ status.running ? t("proxy.stopShort") : t("proxy.startShort") }}
        </AppButton>

        <!-- Port input -->
        <div class="inline-flex items-center gap-0.5 px-1.5 h-7 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[12px] shrink-0">
          <span
            class="w-1.5 h-1.5 rounded-full shrink-0 mr-0.5"
            :class="status.running ? 'bg-[var(--success)]' : 'bg-[var(--text-muted)]'"
          />
          <span class="text-[var(--text-muted)] font-mono">:</span>
          <input
            :value="portText"
            type="text"
            inputmode="numeric"
            maxlength="5"
            :disabled="status.running"
            class="bg-transparent font-mono text-[12px] text-[var(--text-primary)] outline-none disabled:opacity-80"
            :style="{ width: `${Math.max(4, portText.length)}ch` }"
            @input="onPortInput"
          />
        </div>

        <!-- System Proxy Toggle (compact) -->
        <button
          type="button"
          :disabled="togglingSysProxy || !status.running"
          class="h-7 px-2 rounded-lg border text-[12px] font-medium inline-flex items-center gap-1.5 whitespace-nowrap shrink-0 transition-colors cursor-pointer disabled:opacity-45"
          :class="
            status.systemProxyEnabled
              ? 'bg-[var(--success)]/15 border-[var(--success)]/45 text-[var(--success)]'
              : 'bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
          "
          :title="t('proxy.sysProxyTooltip')"
          @click="handleToggleSystemProxy"
        >
          <span
            class="w-1.5 h-1.5 rounded-full"
            :class="status.systemProxyEnabled ? 'bg-[var(--success)]' : 'bg-[var(--text-muted)]'"
          />
          <span>{{ t("proxy.sysProxyShort") }}</span>
        </button>

        <!-- Compact Cert & Mobile QR Trigger -->
        <button
          type="button"
          class="h-7 px-2 rounded-lg border text-[12px] font-medium inline-flex items-center gap-1 whitespace-nowrap shrink-0 transition-colors cursor-pointer"
          :class="
            status.caTrusted
              ? 'bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
              : 'bg-[var(--warning)]/15 border-[var(--warning)]/45 text-[var(--warning)]'
          "
          :title="status.caTrusted ? t('proxy.certReady') : t('proxy.certSetup')"
          @click="showCertModal = true"
        >
          <AppIcon
            :name="status.caTrusted ? 'shield-check' : 'shield'"
            :size="13"
            :class="status.caTrusted ? 'text-[var(--success)]' : 'text-[var(--warning)]'"
          />
          <span>{{ t("proxy.certShort") }}</span>
        </button>

        <!-- Global Delay / Fault Injection Trigger -->
        <button
          type="button"
          class="h-7 px-2 rounded-lg border text-[12px] font-medium inline-flex items-center gap-1 whitespace-nowrap shrink-0 transition-colors cursor-pointer"
          :class="
            faultConfig.enabled
              ? 'bg-[var(--warning)]/18 border-[var(--warning)]/55 text-[var(--warning)]'
              : 'bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
          "
          :title="t('proxy.faultBtnTooltip')"
          @click="showFaultModal = true"
        >
          <AppIcon
            name="zap"
            :size="12"
            :class="faultConfig.enabled ? 'text-[var(--warning)]' : ''"
          />
          <span>{{ faultConfig.enabled ? faultActiveSummary : t("proxy.faultShort") }}</span>
        </button>

        <!-- Emergency Restore -->
        <AppButton
          v-if="status.hasSysproxyBackup && !status.running"
          size="xs"
          variant="danger"
          class="whitespace-nowrap shrink-0"
          @click="handleEmergencyRestore"
        >
          {{ t("proxy.emergencyRestore") }}
        </AppButton>
      </div>

      <!-- Right: Sub-view tabs + Quick Actions -->
      <div class="flex items-center gap-1 shrink-0">
        <div class="inline-flex rounded-lg bg-[var(--bg-elevated)] p-0.5 border border-[var(--border-subtle)] shrink-0">
          <button
            type="button"
            class="px-2 py-1 rounded-md text-[12px] font-medium whitespace-nowrap cursor-pointer transition-colors"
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
            class="px-2 py-1 rounded-md text-[12px] font-medium whitespace-nowrap cursor-pointer transition-colors"
            :class="
              subView === 'rules'
                ? 'bg-[var(--accent)] text-white'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
            "
            @click="subView = 'rules'"
          >
            {{ t("proxy.tabRules") }}<span v-if="status.activeRuleCount > 0" class="ml-0.5 opacity-85">({{ status.activeRuleCount }})</span>
          </button>
          <button
            type="button"
            class="px-2 py-1 rounded-md text-[12px] font-medium whitespace-nowrap cursor-pointer transition-colors"
            :class="
              subView === 'filters'
                ? 'bg-[var(--accent)] text-white'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
            "
            @click="subView = 'filters'"
          >
            <span class="inline-flex items-center gap-1">
              {{ t("proxy.tabFilters") }}
              <span
                v-if="hasActiveFilter"
                class="w-1.5 h-1.5 rounded-full shrink-0"
                :class="subView === 'filters' ? 'bg-white' : 'bg-[var(--warning)]'"
              />
            </span>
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
      <!-- Active App/Device Whitelist Reminder Banner -->
      <div
        v-if="activeWhitelistApps.length > 0"
        class="px-2.5 py-1.5 rounded-lg bg-[var(--warning)]/14 border border-[var(--warning)]/35 flex items-center justify-between gap-2 text-[12px] shrink-0"
      >
        <div class="flex items-center gap-1.5 min-w-0 text-[var(--warning)] font-medium">
          <AppIcon name="filter" :size="13" class="shrink-0" />
          <span class="truncate">
            {{ t("proxy.whitelistBanner", { apps: activeWhitelistApps.join(", ") }) }}
          </span>
        </div>
        <div class="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            class="px-2 py-0.5 rounded-md text-[11.5px] bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-primary)] hover:bg-[var(--bg-hover)] cursor-pointer transition-colors"
            @click="
              filterHighlightApps = [...activeWhitelistApps];
              subView = 'filters';
            "
          >
            {{ t("proxy.whitelistAdjust") }}
          </button>
          <button
            type="button"
            class="px-2 py-0.5 rounded-md text-[11.5px] bg-[var(--warning)] text-white font-medium hover:opacity-90 cursor-pointer transition-opacity"
            @click="restoreAllAppsFilter"
          >
            {{ t("proxy.whitelistRestoreAll") }}
          </button>
        </div>
      </div>

      <!-- Filter Bar (single-line, search shrinks first) -->
      <div class="flex flex-nowrap items-center gap-1.5 shrink-0 overflow-x-auto">
        <div class="relative flex-1 min-w-[88px]">
          <AppIcon
            name="search"
            :size="14"
            class="absolute left-2.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)] pointer-events-none"
          />
          <input
            v-model="searchQuery"
            type="text"
            :aria-label="t('proxy.searchPlaceholder')"
            class="w-full h-7.5 pl-8 pr-3 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[12.5px] outline-none focus:border-[var(--accent)]"
          />
        </div>

        <div class="inline-flex items-center gap-1 shrink-0">
          <button
            v-for="tf in (['all', 'api', 'asset', 'image', 'error'] as const)"
            :key="tf"
            type="button"
            class="h-7 px-2 rounded-lg text-[12px] border whitespace-nowrap shrink-0 cursor-pointer transition-colors"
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

        <!-- Group by Domain Toggle -->
        <button
          type="button"
          class="h-7 px-2 rounded-lg text-[12px] border inline-flex items-center gap-1 whitespace-nowrap shrink-0 cursor-pointer transition-colors"
          :class="
            groupByHost
              ? 'bg-[var(--accent-soft)] border-[var(--accent)] text-[var(--accent)] font-medium'
              : 'bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
          "
          :title="t('proxy.groupByHostTip')"
          @click="groupByHost = !groupByHost"
        >
          <AppIcon name="layers" :size="12" />
          {{ t("proxy.groupByHost") }}
        </button>

        <button
          v-if="groupByHost && allHostsInView.length > 0"
          type="button"
          class="h-7 px-2 rounded-lg text-[11.5px] border bg-[var(--bg-surface)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] whitespace-nowrap shrink-0 cursor-pointer"
          @click="toggleCollapseAll"
        >
          {{ allCollapsed ? t("proxy.expandAll") : t("proxy.collapseAll") }}
        </button>

        <span class="text-[11px] font-mono text-[var(--text-muted)] ml-auto whitespace-nowrap shrink-0">
          {{ filteredExchanges.length }}/{{ exchanges.length }}
          <template v-if="status.memBodyBytes > 0">
            · {{ formatBytes(status.memBodyBytes) }}
          </template>
        </span>
      </div>

      <!-- Split Pane: Virtual List + Inspector -->
      <div
        ref="splitContainerRef"
        class="flex-1 flex min-h-0 min-w-0 gap-0 overflow-hidden"
      >
        <!-- Left: Virtualized Request List (Grouped by Domain or Flat) -->
        <div
          class="panel-card @container flex flex-col min-h-0 min-w-0 overflow-hidden"
          :style="{ width: `${splitRatio * 100}%` }"
        >
          <div
            ref="listScrollRef"
            class="flex-1 overflow-y-auto min-h-0 relative"
            @scroll="handleListScroll"
          >
            <div
              v-if="virtualRows.length === 0"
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
                <template v-for="row in visibleRows" :key="row.key">
                  <!-- Domain Group Header Row -->
                  <div
                    v-if="row.kind === 'group'"
                    class="px-3 flex items-center gap-2 border-b border-[var(--border-subtle)] bg-[var(--bg-elevated)]/75 hover:bg-[var(--bg-hover)]/80 cursor-pointer select-none transition-colors"
                    :style="{ height: `${ROW_HEIGHT}px` }"
                    :class="{ 'proxy-new-flash': flashingHosts.has(row.host) }"
                    @click="toggleHostCollapse(row.host)"
                  >
                    <span class="w-3.5 text-center text-[12px] text-[var(--text-muted)] shrink-0">
                      {{ row.collapsed ? "▸" : "▾" }}
                    </span>
                    <AppIcon name="globe" :size="13" class="text-[var(--accent)] shrink-0" />
                    <span class="text-[13px] font-semibold text-[var(--text-primary)] truncate flex-1 min-w-0">
                      {{ row.host }}
                    </span>
                    <span
                      v-if="row.rewriteCount > 0"
                      class="px-1.5 py-0.5 rounded text-[11px] font-semibold bg-[var(--warning)]/18 text-[var(--warning)] shrink-0"
                    >
                      {{ t("proxy.badgeRewritten") }} {{ row.rewriteCount }}
                    </span>
                    <span
                      v-if="row.errorCount > 0"
                      class="px-1.5 py-0.5 rounded text-[11px] font-semibold tabular-nums bg-[var(--danger)]/15 text-[var(--danger)] shrink-0"
                    >
                      {{ row.errorCount }} ERR
                    </span>
                    <span
                      v-if="showProcessName && row.latestApp"
                      class="hidden @[360px]:inline text-[11.5px] text-[var(--text-muted)] truncate max-w-[88px] shrink"
                      :title="row.latestApp"
                    >
                      {{ row.latestApp }}
                    </span>
                    <span class="px-2 py-0.5 rounded-full bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[11.5px] font-medium tabular-nums text-[var(--text-secondary)] shrink-0">
                      {{ row.count }}
                    </span>
                  </div>

                  <!-- Request Item Row (Compact Single-Line 38px, Crisp Sans Typography, Process on Right) -->
                  <div
                    v-else
                    class="pr-3 flex items-center gap-2 border-b border-[var(--border-subtle)] cursor-pointer select-none transition-colors"
                    :style="{ height: `${ROW_HEIGHT}px` }"
                    :class="[
                      row.grouped ? 'pl-5.5' : 'pl-3',
                      selectedId === row.item.id
                        ? 'bg-[var(--accent-soft)] shadow-[inset_2.5px_0_0_var(--accent)]'
                        : 'hover:bg-[var(--bg-hover)]/70',
                      { 'proxy-new-flash': flashingIds.has(row.item.id) },
                    ]"
                    @click="selectExchange(row.item.id)"
                    @contextmenu="openContextMenu($event, row.item)"
                  >
                    <!-- Status badge -->
                    <span
                      class="w-9 text-center py-0.5 rounded-md text-[11.5px] font-semibold tabular-nums shrink-0 leading-none"
                      :class="statusBadgeClass(row.item.status, row.item.error)"
                    >
                      {{ row.item.status || "ERR" }}
                    </span>

                    <!-- Method -->
                    <span
                      class="w-[54px] text-[11.5px] font-semibold tracking-tight shrink-0"
                      :class="methodColorClass(row.item.method)"
                    >
                      {{ row.item.method }}
                    </span>

                    <!-- Single-line Path (or Host + Path in flat mode) + Badges -->
                    <span
                      class="text-[12.5px] font-normal text-[var(--text-primary)] truncate flex-1 min-w-[64px]"
                      :title="row.item.url"
                    >
                      <span v-if="!row.grouped" class="text-[var(--text-muted)]">{{ row.item.host }}</span>{{ row.item.path }}
                    </span>
                    <span
                      v-if="faultRowBadgeText(row.item)"
                      class="px-1.5 py-0.5 rounded text-[11px] font-semibold shrink-0 leading-none"
                      :class="
                        row.item.injectedFault
                          ? 'bg-[var(--danger)]/18 text-[var(--danger)]'
                          : 'bg-[var(--warning)]/18 text-[var(--warning)]'
                      "
                      :title="row.item.matchedRules.join(', ')"
                    >
                      {{ faultRowBadgeText(row.item) }}
                    </span>
                    <span
                      v-if="
                        (row.item.hasRewrite || row.item.isMocked || row.item.matchedRules.length > 0) &&
                        (row.item.isMocked || row.item.rewrittenUrl || !faultRowBadgeText(row.item))
                      "
                      class="px-1.5 py-0.5 rounded text-[11px] font-semibold bg-[var(--warning)]/18 text-[var(--warning)] shrink-0 leading-none"
                      :title="row.item.matchedRules.join(', ')"
                    >
                      {{ rewriteBadgeText(row.item) }}
                    </span>
                    <span
                      v-if="row.item.resBodyState === 'spilled'"
                      class="px-1.5 py-0.5 rounded text-[11px] bg-[var(--bg-elevated)] text-[var(--text-muted)] shrink-0 leading-none"
                      :title="t('proxy.spilledBadgeHint')"
                    >
                      Disk
                    </span>

                    <!-- Process Name on the Right (toggleable in Settings) -->
                    <span
                      v-if="showProcessName && row.item.clientApp"
                      class="hidden @[400px]:inline text-[11.5px] text-[var(--text-muted)] truncate max-w-[130px] shrink"
                      :title="formatClientAppLabel(row.item.clientApp, row.item.clientIp)"
                    >
                      {{ formatClientAppLabel(row.item.clientApp, row.item.clientIp) }}
                    </span>

                    <!-- Duration (hides before start time when pane narrows) -->
                    <span class="hidden @[320px]:inline text-right shrink-0 text-[11.5px] tabular-nums text-[var(--text-muted)]">
                      {{ row.item.durationMs }}ms
                    </span>

                    <!-- Start Time HH:mm:ss pinned to far right -->
                    <span class="hidden @[270px]:inline text-right shrink-0 text-[11.5px] font-mono tabular-nums text-[var(--text-muted)]">
                      {{ formatClockTime(row.item.startedAt) }}
                    </span>
                  </div>
                </template>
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
        <div class="panel-card flex-1 flex flex-col min-h-0 min-w-0 overflow-hidden">
          <div
            v-if="!detail"
            class="h-full flex flex-col items-center justify-center text-[var(--text-muted)] text-[13px] gap-1.5"
          >
            <AppIcon name="search" :size="22" class="opacity-40" />
            <span>{{ loadingDetail ? t("common.loading") : t("proxy.selectToInspect") }}</span>
          </div>

          <template v-else>
            <!-- Polished Summary Header + Single-Row Action Bar -->
            <div class="px-3 py-2.5 border-b border-[var(--border-subtle)] bg-[var(--bg-elevated)]/30 space-y-2 shrink-0">
              <!-- Row 1: Status + Meta + 3 Quick Icon Buttons (QR / Note / Copy Summary) -->
              <div class="flex items-center justify-between gap-2 min-w-0">
                <div class="flex items-center gap-1.5 flex-wrap min-w-0">
                  <span
                    class="px-1.5 py-0.5 rounded-md text-[11px] font-mono font-bold shrink-0"
                    :class="statusBadgeClass(detail.summary.status, detail.summary.error)"
                  >
                    {{ detail.summary.status || "ERR" }}
                  </span>
                  <span
                    class="font-mono font-bold text-[12px] shrink-0"
                    :class="methodColorClass(detail.summary.method)"
                  >
                    {{ detail.summary.method }}
                  </span>
                  <span
                    v-if="detail.summary.hasRewrite || detail.summary.isMocked || detail.summary.matchedRules.length > 0"
                    class="px-1.5 py-0.5 rounded-md text-[10.5px] font-semibold bg-[var(--warning)]/18 text-[var(--warning)] shrink-0"
                    :title="detail.summary.matchedRules.join(', ')"
                  >
                    {{ rewriteBadgeText(detail.summary) }}
                  </span>
                  <span class="text-[11.5px] font-mono tabular-nums text-[var(--text-muted)] truncate">
                    {{ detail.summary.durationMs }}ms · {{ formatClockTime(detail.summary.startedAt) }} · {{ formatBytes(detail.summary.resSize) }} · {{ formatClientAppLabel(detail.summary.clientApp, detail.summary.clientIp) }}
                  </span>
                </div>

                <!-- 3 Compact Utility Icons on Right -->
                <div class="flex items-center gap-1 shrink-0">
                  <button
                    v-if="appStore.settings.modules.qrcode"
                    type="button"
                    class="w-6.5 h-6.5 rounded-lg border border-transparent flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--accent)] hover:bg-[var(--bg-surface)] hover:border-[var(--border-subtle)] transition-colors cursor-pointer"
                    :title="t('proxy.toQr')"
                    @click="handleSendUrlToQr"
                  >
                    <AppIcon name="qrcode" :size="13" />
                  </button>
                  <button
                    type="button"
                    class="w-6.5 h-6.5 rounded-lg border border-transparent flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--accent)] hover:bg-[var(--bg-surface)] hover:border-[var(--border-subtle)] transition-colors cursor-pointer"
                    :title="t('proxy.toNote')"
                    @click="handleSaveToNote"
                  >
                    <AppIcon name="note" :size="13" />
                  </button>
                  <button
                    type="button"
                    class="w-6.5 h-6.5 rounded-lg border border-transparent flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--accent)] hover:bg-[var(--bg-surface)] hover:border-[var(--border-subtle)] transition-colors cursor-pointer"
                    :title="t('proxy.copyNoteSummary')"
                    @click="handleCopyNoteSummary"
                  >
                    <AppIcon name="copy" :size="13" />
                  </button>
                </div>
              </div>

              <!-- Row 2: Framed URL Bar (max 4 lines, scroll on overflow) -->
              <div class="px-3 py-1.5 rounded-lg bg-[var(--bg-elevated)]/80 border border-[var(--border-subtle)] text-[12.5px] leading-[20px] max-h-[94px] overflow-y-auto break-all selectable">
                <span class="text-[var(--text-muted)]">{{ detail.summary.scheme }}://{{ detail.summary.host }}</span><span class="text-[var(--text-primary)] font-medium">{{ detail.summary.path }}</span>
              </div>

              <div
                v-if="detail.summary.rewrittenUrl"
                class="px-2.5 py-1 rounded-lg bg-[var(--warning)]/10 border border-[var(--warning)]/25 font-mono text-[11.5px] leading-[18px] max-h-[82px] overflow-y-auto text-[var(--warning)] break-all selectable"
              >
                <AppIcon name="zap" :size="12" class="inline-block align-[-2px] mr-0.5" />→ {{ detail.summary.rewrittenUrl }}
              </div>

              <!-- Row 3: Clean Single-Row Primary Actions with Visual Hierarchy -->
              <div class="flex items-center gap-1.5 overflow-x-auto">
                <button
                  type="button"
                  class="h-7 px-2.5 rounded-lg text-[12px] font-medium inline-flex items-center gap-1.5 whitespace-nowrap shrink-0 bg-[var(--bg-surface)] text-[var(--text-secondary)] border border-[var(--border-subtle)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors cursor-pointer"
                  @click="openReplayFromDetail(true)"
                >
                  <AppIcon name="send" :size="12" /> {{ t("proxy.replay") }}
                </button>
                <button
                  type="button"
                  class="h-7 px-2.5 rounded-lg text-[12px] font-medium inline-flex items-center gap-1.5 whitespace-nowrap shrink-0 bg-[var(--bg-surface)] text-[var(--text-secondary)] border border-[var(--border-subtle)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors cursor-pointer"
                  @click="handleCopyText(detail.curlCommand)"
                >
                  <AppIcon name="copy" :size="12" /> cURL
                </button>
                <button
                  type="button"
                  class="h-7 px-2.5 rounded-lg text-[12px] font-medium inline-flex items-center gap-1.5 whitespace-nowrap shrink-0 bg-[var(--bg-surface)] text-[var(--text-secondary)] border border-[var(--border-subtle)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors cursor-pointer"
                  @click="openQuickRuleFromExchange(detail.summary, 'remote')"
                >
                  Map Remote
                </button>
                <button
                  type="button"
                  class="h-7 px-2.5 rounded-lg text-[12px] font-medium inline-flex items-center gap-1.5 whitespace-nowrap shrink-0 bg-[var(--bg-surface)] text-[var(--text-secondary)] border border-[var(--border-subtle)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors cursor-pointer"
                  @click="openQuickRuleFromExchange(detail.summary, 'local')"
                >
                  Map Local
                </button>
              </div>
            </div>

            <!-- Detail Tabs -->
            <div class="px-3 pt-1.5 border-b border-[var(--border-subtle)] flex items-center justify-between gap-2 shrink-0">
              <div class="flex items-center gap-1 overflow-x-auto min-w-0">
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
                  style="font-size: 12.5px"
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
              <button
                type="button"
                class="mb-1 w-7 h-7 rounded-lg flex items-center justify-center shrink-0 transition-colors cursor-pointer"
                :class="
                  showFindBar
                    ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                    : 'text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]'
                "
                :title="t('proxy.findInDetailTip')"
                @click="showFindBar ? closeFindBar() : openFindBar()"
              >
                <AppIcon name="search" :size="13" />
              </button>
            </div>

            <!-- Unified Find Bar (Ctrl+F, works across all detail tabs with Prev/Next navigation) -->
            <div
              v-if="showFindBar"
              class="px-3 py-1.5 border-b border-[var(--border-subtle)] bg-[var(--bg-elevated)]/70 flex items-center gap-1.5 shrink-0"
            >
              <AppIcon name="search" :size="13" class="text-[var(--text-muted)] shrink-0" />
              <input
                ref="findInputRef"
                v-model="detailFindQuery"
                type="text"
                :aria-label="t('proxy.findInDetailPlaceholder')"
                class="flex-1 min-w-0 h-7 px-2 rounded-md bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[12px] outline-none focus:border-[var(--accent)]"
                @keydown.enter.exact.prevent="jumpFind(1)"
                @keydown.shift.enter.prevent="jumpFind(-1)"
                @keydown.esc.prevent="closeFindBar"
              />
              <span
                v-if="detailFindQuery.trim()"
                class="text-[11px] font-mono text-[var(--text-muted)] px-1 shrink-0"
              >
                {{ findTotal > 0 ? `${findIndex + 1}/${findTotal}` : "0/0" }}
              </span>
              <button
                type="button"
                :disabled="findTotal === 0"
                class="w-6 h-6 rounded-md flex items-center justify-center text-[11px] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] disabled:opacity-35 cursor-pointer shrink-0"
                :title="t('proxy.findPrev')"
                @click="jumpFind(-1)"
              >
                ▲
              </button>
              <button
                type="button"
                :disabled="findTotal === 0"
                class="w-6 h-6 rounded-md flex items-center justify-center text-[11px] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] disabled:opacity-35 cursor-pointer shrink-0"
                :title="t('proxy.findNext')"
                @click="jumpFind(1)"
              >
                ▼
              </button>
              <button
                type="button"
                class="w-6 h-6 rounded-md flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] cursor-pointer shrink-0"
                :title="t('common.close')"
                @click="closeFindBar"
              >
                <AppIcon name="close" :size="12" />
              </button>
            </div>

            <!-- Detail Tab Content -->
            <div ref="detailContentRef" class="flex-1 overflow-y-auto p-3 min-h-0 text-[12.5px]">
              <!-- Overview -->
              <div v-if="detailTab === 'overview'" class="space-y-2 selectable">
                <div class="grid grid-cols-[110px_1fr] gap-y-1.5 gap-x-2 text-[12px]">
                  <span class="text-[var(--text-muted)]">URL</span>
                  <span class="font-mono break-all" v-html="hl(detail.summary.url)" />
                  <template v-if="detail.summary.rewrittenUrl">
                    <span class="text-[var(--text-muted)]">{{ t("proxy.rewrittenTo") }}</span>
                    <span class="font-mono text-[var(--warning)] break-all" v-html="hl(detail.summary.rewrittenUrl)" />
                  </template>
                  <span class="text-[var(--text-muted)]">Method / Status</span>
                  <span class="font-mono">{{ detail.summary.method }} · {{ detail.summary.status }}</span>
                  <span class="text-[var(--text-muted)]">Content-Type</span>
                  <span class="font-mono" v-html="hl(detail.summary.contentType || '-')" />
                  <span class="text-[var(--text-muted)]">{{ t("proxy.clientApp") }}</span>
                  <span class="font-mono" v-html="hl(`${formatClientAppLabel(detail.summary.clientApp, detail.summary.clientIp)} (${detail.summary.clientIp})`)" />
                  <span class="text-[var(--text-muted)]">{{ t("proxy.startedAt") }}</span>
                  <span class="font-mono tabular-nums" v-html="hl(formatFullTimestamp(detail.summary.startedAt))" />
                  <span class="text-[var(--text-muted)]">{{ t("proxy.sizeAndTime") }}</span>
                  <span class="font-mono">
                    Req {{ formatBytes(detail.summary.reqSize) }} / Res {{ formatBytes(detail.summary.resSize) }} · {{ detail.summary.durationMs }}ms
                  </span>
                  <template v-if="detail.summary.matchedRules.length > 0">
                    <span class="text-[var(--text-muted)]">{{ t("proxy.matchedRules") }}</span>
                    <span class="text-[var(--warning)]" v-html="hl(detail.summary.matchedRules.join(', '))" />
                  </template>
                  <template v-if="(detail.summary.addedDelayMs ?? 0) > 0">
                    <span class="text-[var(--text-muted)]">{{ t("proxy.overviewAddedDelay") }}</span>
                    <span class="font-mono text-[var(--warning)]">
                      {{ formatDelayMsLabel(detail.summary.addedDelayMs ?? 0) }} ({{ detail.summary.addedDelayMs }}ms)
                    </span>
                  </template>
                  <template v-if="detail.summary.injectedFault">
                    <span class="text-[var(--text-muted)]">{{ t("proxy.overviewInjectedFault") }}</span>
                    <span class="font-mono text-[var(--danger)]">
                      {{
                        formatInjectedFaultLabel(detail.summary.injectedFault, {
                          timeout: t("proxy.faultModeTimeout"),
                          reset: t("proxy.faultModeReset"),
                        })
                      }}
                    </span>
                  </template>
                  <template v-if="detail.summary.error">
                    <span class="text-[var(--text-muted)]">Error</span>
                    <span class="text-[var(--danger)] font-mono break-all" v-html="hl(detail.summary.error)" />
                  </template>
                </div>
              </div>

              <!-- Request Headers -->
              <div v-else-if="detailTab === 'reqHeaders'" class="space-y-1 text-[12.5px] leading-relaxed selectable">
                <div
                  v-for="(h, i) in detail.reqHeaders"
                  :key="i"
                  class="grid grid-cols-[160px_1fr] gap-2 py-1 border-b border-[var(--border-subtle)]/60"
                >
                  <span class="text-[var(--accent)] font-medium break-all" v-html="hl(h.name)" />
                  <span class="text-[var(--text-primary)] font-mono text-[12.5px] break-all" v-html="hl(h.value)" />
                </div>
              </div>

              <!-- Response Headers -->
              <div v-else-if="detailTab === 'resHeaders'" class="space-y-1 text-[12.5px] leading-relaxed selectable">
                <div
                  v-for="(h, i) in detail.resHeaders"
                  :key="i"
                  class="grid grid-cols-[160px_1fr] gap-2 py-1 border-b border-[var(--border-subtle)]/60"
                >
                  <span class="text-[var(--accent)] font-medium break-all" v-html="hl(h.name)" />
                  <span class="text-[var(--text-primary)] font-mono text-[12.5px] break-all" v-html="hl(h.value)" />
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
                      ? { side: 'request' as const, body: detail.reqBody, view: reqBodyView }
                      : { side: 'response' as const, body: detail.resBody, view: resBodyView },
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
                        <AppButton size="xs" @click="editProxyImage(bundle.body)">
                          <AppIcon name="edit" :size="12" /> {{ t("lightbox.edit") }}
                        </AppButton>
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

                  <!-- Text / JSON / Decoded Form Body Viewer -->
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

                      <!-- Nested JSON / Form Secondary Expand Toggle -->
                      <button
                        v-if="bodyViewMode === 'pretty'"
                        type="button"
                        class="h-6.5 px-2 rounded-lg text-[11px] border whitespace-nowrap cursor-pointer transition-colors"
                        :class="
                          expandNestedJson
                            ? 'bg-[var(--accent-soft)] border-[var(--accent)]/60 text-[var(--accent)] font-medium'
                            : 'bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-muted)]'
                        "
                        :title="t('proxy.nestedJsonTip')"
                        @click="expandNestedJson = !expandNestedJson"
                      >
                        {{ t("proxy.nestedJsonToggle") }}
                      </button>

                      <div class="flex-1" />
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
                      class="flex-1 overflow-auto p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12.5px] leading-[1.6] whitespace-pre-wrap break-all selectable m-0"
                      v-html="bundle.view.html"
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
                      <span class="text-[var(--text-muted)]" v-html="hl(`${h.name}:`)" /> <span v-html="hl(h.value)" />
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
                      <span class="text-[var(--accent)]" v-html="hl(`${h.name}:`)" /> <span v-html="hl(h.value)" />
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
      :highlight-apps="filterHighlightApps"
      @save="handleSaveFilterConfig"
    />

    <!-- Context Menu (includes Edit & Replay) -->
    <Teleport to="body">
      <div
        v-if="ctxMenu"
        ref="ctxMenuRef"
        class="fixed z-50 w-max min-w-[160px] max-w-[calc(100vw-20px)] max-h-[85vh] overflow-y-auto py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px]"
        style="box-shadow: var(--shadow-popover)"
        :style="{ left: `${ctxMenu.x}px`, top: `${ctxMenu.y}px` }"
        @click.stop
      >
        <button
          type="button"
          class="block w-full px-3 py-1.5 text-left whitespace-nowrap truncate hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="openReplayFromExchange(ctxMenu.item)"
        >
          {{ t("proxy.ctxReplay") }}
        </button>
        <button
          type="button"
          class="block w-full px-3 py-1.5 text-left whitespace-nowrap truncate hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="openQuickRuleFromExchange(ctxMenu.item, 'remote')"
        >
          {{ t("proxy.ctxMapRemote") }}
        </button>
        <button
          type="button"
          class="block w-full px-3 py-1.5 text-left whitespace-nowrap truncate hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="openQuickRuleFromExchange(ctxMenu.item, 'local')"
        >
          {{ t("proxy.ctxMapLocal") }}
        </button>
        <button
          type="button"
          class="block w-full px-3 py-1.5 text-left whitespace-nowrap truncate hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="openQuickRuleFromExchange(ctxMenu.item, 'fault')"
        >
          {{ t("proxy.ctxFault") }}
        </button>
        <button
          type="button"
          class="block w-full px-3 py-1.5 text-left whitespace-nowrap truncate hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="quickCopyCurlFromCtx(ctxMenu.item)"
        >
          {{ t("proxy.ctxCopyCurl") }}
        </button>
        <div class="my-1 border-t border-[var(--border-subtle)]" />
        <button
          type="button"
          class="block w-full px-3 py-1.5 text-left whitespace-nowrap truncate hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="quickFilterApp(ctxMenu.item.clientApp, 'whitelist')"
        >
          {{ t("proxy.ctxOnlyApp", { app: ctxMenu.item.clientApp }) }}
        </button>
        <button
          type="button"
          class="block w-full px-3 py-1.5 text-left whitespace-nowrap truncate hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="quickFilterApp(ctxMenu.item.clientApp, 'blacklist')"
        >
          {{ t("proxy.ctxIgnoreApp", { app: ctxMenu.item.clientApp }) }}
        </button>
        <button
          type="button"
          class="block w-full px-3 py-1.5 text-left whitespace-nowrap truncate hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="quickFilterHost(ctxMenu.item.host, 'whitelist')"
        >
          {{ t("proxy.ctxOnlyHost", { host: ctxMenu.item.host }) }}
        </button>
        <button
          type="button"
          class="block w-full px-3 py-1.5 text-left whitespace-nowrap truncate hover:bg-[var(--bg-hover)] cursor-pointer"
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

    <ProxyFaultModal
      :open="showFaultModal"
      :config="faultConfig"
      @close="showFaultModal = false"
      @save="handleSaveFaultConfig"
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
