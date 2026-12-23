<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { useI18n } from "@/i18n";
import { tryFormatJson } from "@/utils/jsonHighlight";
import {
  createDefaultRuleFault,
  DEFAULT_FAULT_STATUS,
  DEFAULT_FAULT_TIMEOUT_SEC,
  describeFaultBrief,
  formatSecondsInput,
  MAX_FAULT_DELAY_SEC,
  MAX_FAULT_TIMEOUT_SEC,
  parseSecondsInput,
  sanitizeSecondsTyping,
} from "@/utils/faultFormat";
import type {
  ProxyFaultMode,
  ProxyHeaderOp,
  ProxyRule,
  ProxyRuleFault,
  ProxyRuleGroup,
} from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppModal from "@/components/ui/AppModal.vue";
import AppSwitch from "@/components/ui/AppSwitch.vue";

const props = defineProps<{
  open: boolean;
  rule: ProxyRule | null;
  groups: ProxyRuleGroup[];
  defaultGroupId: string;
}>();

const emit = defineEmits<{
  close: [];
  save: [rule: ProxyRule];
}>();

const { t } = useI18n();

const ALL_METHODS = ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "HEAD"];

const CONTENT_TYPE_PRESETS = [
  "application/json; charset=utf-8",
  "text/plain; charset=utf-8",
  "text/html; charset=utf-8",
  "application/javascript; charset=utf-8",
  "text/css; charset=utf-8",
  "application/xml; charset=utf-8",
  "application/octet-stream",
] as const;

const CUSTOM_CT_SENTINEL = "__custom__";

type UiMode = "remote" | "local";

const draft = ref<ProxyRule>(createBlankRule("default"));
const uiMode = ref<UiMode>("remote");
const ctPreset = ref<string>(CONTENT_TYPE_PRESETS[0]);
const faultExpanded = ref(false);
const faultDraft = ref<ProxyRuleFault>(createDefaultRuleFault());
const faultDelayText = ref("");
const faultTimeoutText = ref(String(DEFAULT_FAULT_TIMEOUT_SEC));

const hasLocalFile = computed(() => draft.value.mapLocalPath.trim().length > 0);
const faultSummaryText = computed(() => {
  if (!faultDraft.value.enabled) return "";
  const preview = describeFaultBrief(
    {
      ...faultDraft.value,
      delaySec: parseSecondsInput(faultDelayText.value, MAX_FAULT_DELAY_SEC),
    },
    {
      timeout: t("proxy.faultModeTimeout"),
      reset: t("proxy.faultModeReset"),
    }
  );
  return preview || t("proxy.faultBypassBadge");
});

function createBlankRule(groupId: string): ProxyRule {
  return {
    id: "",
    groupId,
    name: "",
    enabled: true,
    sortOrder: 0,
    matchPattern: "",
    matchType: "wildcard",
    methods: [],
    ruleKind: "map_remote",
    mapRemoteUrl: "",
    rewriteHost: true,
    rewriteCookie: true,
    autoCors: false,
    skipTlsVerify: false,
    headerOps: [],
    mockStatus: 200,
    mockContentType: CONTENT_TYPE_PRESETS[0],
    mockBody: '{\n  "code": 0,\n  "data": {}\n}',
    mapLocalPath: "",
    createdAt: 0,
    updatedAt: 0,
  };
}

function syncCtPresetFromDraft() {
  const val = (draft.value.mockContentType || "").trim();
  const matched = CONTENT_TYPE_PRESETS.find(
    (p) => p.toLowerCase() === val.toLowerCase()
  );
  if (matched) {
    ctPreset.value = matched;
    draft.value.mockContentType = matched;
  } else if (!val) {
    ctPreset.value = CONTENT_TYPE_PRESETS[0];
    draft.value.mockContentType = CONTENT_TYPE_PRESETS[0];
  } else {
    ctPreset.value = CUSTOM_CT_SENTINEL;
  }
}

function onCtPresetChange() {
  if (ctPreset.value !== CUSTOM_CT_SENTINEL) {
    draft.value.mockContentType = ctPreset.value;
  }
}

watch(
  () => [props.open, props.rule, props.defaultGroupId] as const,
  ([isOpen, r, gid]) => {
    if (!isOpen) return;
    if (r) {
      const cloned = JSON.parse(JSON.stringify(r)) as ProxyRule;
      if (cloned.mockBody) {
        const { formatted, isJson } = tryFormatJson(cloned.mockBody);
        if (isJson) cloned.mockBody = formatted;
      }
      draft.value = cloned;
      uiMode.value =
        cloned.ruleKind === "mock" || cloned.ruleKind === "map_local"
          ? "local"
          : "remote";
      syncCtPresetFromDraft();
      const rf = cloned.fault ? { ...createDefaultRuleFault(), ...cloned.fault } : createDefaultRuleFault();
      faultDraft.value = rf;
      faultDelayText.value = formatSecondsInput(rf.delaySec);
      faultTimeoutText.value =
        formatSecondsInput(rf.timeoutSec) || String(DEFAULT_FAULT_TIMEOUT_SEC);
      faultExpanded.value = rf.enabled || cloned.ruleKind === "fault";
    } else {
      draft.value = createBlankRule(gid || props.groups[0]?.id || "default");
      uiMode.value = "remote";
      ctPreset.value = CONTENT_TYPE_PRESETS[0];
      faultDraft.value = createDefaultRuleFault();
      faultDelayText.value = "";
      faultTimeoutText.value = String(DEFAULT_FAULT_TIMEOUT_SEC);
      faultExpanded.value = false;
    }
  },
  { immediate: true }
);

function toggleMethod(m: string) {
  const idx = draft.value.methods.indexOf(m);
  if (idx >= 0) {
    draft.value.methods.splice(idx, 1);
  } else {
    draft.value.methods.push(m);
  }
}

function addHeaderOp(target: "request" | "response") {
  draft.value.headerOps.push({
    target,
    action: "set",
    name: "",
    value: "",
  });
}

function removeHeaderOp(index: number) {
  draft.value.headerOps.splice(index, 1);
}

async function pickLocalFile() {
  try {
    const picked = await openFileDialog({ multiple: false, directory: false });
    if (picked && !Array.isArray(picked)) {
      draft.value.mapLocalPath = picked;
    }
  } catch {
    // ignore
  }
}

function clearLocalFile() {
  draft.value.mapLocalPath = "";
}

function formatMockBody() {
  const { formatted, isJson } = tryFormatJson(draft.value.mockBody);
  if (isJson) {
    draft.value.mockBody = formatted;
  }
}

function onFaultDelayInput(e: Event) {
  const target = e.target as HTMLInputElement;
  const cleaned = sanitizeSecondsTyping(target.value);
  faultDelayText.value = cleaned;
  target.value = cleaned;
}

function onFaultDelayBlur() {
  const val = parseSecondsInput(faultDelayText.value, MAX_FAULT_DELAY_SEC);
  faultDraft.value.delaySec = val;
  faultDelayText.value = formatSecondsInput(val);
}

function onFaultTimeoutInput(e: Event) {
  const target = e.target as HTMLInputElement;
  const cleaned = sanitizeSecondsTyping(target.value);
  faultTimeoutText.value = cleaned;
  target.value = cleaned;
}

function onFaultTimeoutBlur() {
  const parsed = parseSecondsInput(faultTimeoutText.value, MAX_FAULT_TIMEOUT_SEC);
  const val = parsed > 0 ? parsed : DEFAULT_FAULT_TIMEOUT_SEC;
  faultDraft.value.timeoutSec = val;
  faultTimeoutText.value = formatSecondsInput(val);
}

function setFaultMode(mode: ProxyFaultMode) {
  faultDraft.value.errorMode = mode;
}

function handleSave() {
  if (!draft.value.matchPattern.trim()) return;
  const cleanedOps: ProxyHeaderOp[] = draft.value.headerOps
    .map((o) => ({
      target: o.target,
      action: o.action,
      name: o.name.trim(),
      value: o.value,
    }))
    .filter((o) => o.name.length > 0);

  const remoteTarget = draft.value.mapRemoteUrl.trim();
  const localPath = draft.value.mapLocalPath.trim();

  const normalizedFault: ProxyRuleFault | null = faultDraft.value.enabled
    ? {
        ...faultDraft.value,
        delaySec: parseSecondsInput(faultDelayText.value, MAX_FAULT_DELAY_SEC),
        timeoutSec: (() => {
          const t = parseSecondsInput(faultTimeoutText.value, MAX_FAULT_TIMEOUT_SEC);
          return t > 0 ? t : DEFAULT_FAULT_TIMEOUT_SEC;
        })(),
        errorRatePct: Number.isFinite(faultDraft.value.errorRatePct)
          ? Math.max(0, Math.min(100, faultDraft.value.errorRatePct))
          : 100,
        errorStatus:
          Number.isFinite(faultDraft.value.errorStatus) &&
          faultDraft.value.errorStatus >= 100 &&
          faultDraft.value.errorStatus <= 599
            ? Math.round(faultDraft.value.errorStatus)
            : DEFAULT_FAULT_STATUS,
      }
    : null;

  const resolvedKind: ProxyRule["ruleKind"] =
    uiMode.value === "local"
      ? localPath
        ? "map_local"
        : "mock"
      : remoteTarget
      ? "map_remote"
      : cleanedOps.length > 0
      ? "header"
      : normalizedFault
      ? "fault"
      : "header";

  emit("save", {
    ...draft.value,
    ruleKind: resolvedKind,
    name: draft.value.name.trim() || draft.value.matchPattern.trim(),
    matchPattern: draft.value.matchPattern.trim(),
    mapRemoteUrl: uiMode.value === "remote" ? remoteTarget : "",
    mapLocalPath: uiMode.value === "local" ? localPath : "",
    headerOps: cleanedOps,
    fault: normalizedFault,
  });
}
</script>

<template>
  <AppModal
    :open="props.open"
    :title="draft.id ? t('proxy.editRule') : t('proxy.newRule')"
    max-width="680px"
    @close="emit('close')"
  >
    <div class="space-y-3 text-[13px] max-h-[72vh] overflow-y-auto overflow-x-hidden pr-1">
      <!-- Name & Group -->
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
        <div class="min-w-0">
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.ruleName") }}</label>
          <input
            v-model="draft.name"
            type="text"
            :placeholder="t('proxy.ruleNamePlaceholder')"
            class="w-full min-w-0 h-8.5 px-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px] outline-none focus:border-[var(--accent)]"
          />
        </div>
        <div class="min-w-0">
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.ruleGroup") }}</label>
          <select
            v-model="draft.groupId"
            class="w-full min-w-0 h-8.5 px-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px] outline-none"
          >
            <option v-for="g in props.groups" :key="g.id" :value="g.id">{{ g.name }}</option>
          </select>
        </div>
      </div>

      <!-- URL Match Pattern -->
      <div class="grid grid-cols-[minmax(0,1fr)_110px] gap-2">
        <div class="min-w-0">
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.matchPattern") }}</label>
          <input
            v-model="draft.matchPattern"
            type="text"
            placeholder="http://localhost:5173/api/*  or  https://api.prod.com/*"
            class="w-full min-w-0 h-8.5 px-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12.5px] outline-none focus:border-[var(--accent)]"
          />
        </div>
        <div class="min-w-0">
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.matchType") }}</label>
          <select
            v-model="draft.matchType"
            class="w-full min-w-0 h-8.5 px-2 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[12.5px] outline-none"
          >
            <option value="wildcard">{{ t("proxy.matchWildcard") }}</option>
            <option value="contains">{{ t("proxy.matchContains") }}</option>
            <option value="regex">{{ t("proxy.matchRegex") }}</option>
          </select>
        </div>
      </div>

      <!-- HTTP Methods -->
      <div class="flex flex-wrap items-center gap-1.5">
        <span class="text-[12px] text-[var(--text-muted)] mr-1">{{ t("proxy.methodsShort") }}:</span>
        <button
          v-for="m in ALL_METHODS"
          :key="m"
          type="button"
          class="px-2 py-0.5 rounded-md text-[11px] font-mono border cursor-pointer transition-colors"
          :class="
            draft.methods.includes(m)
              ? 'bg-[var(--accent-soft)] border-[var(--accent)] text-[var(--accent)] font-semibold'
              : 'bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-muted)]'
          "
          @click="toggleMethod(m)"
        >
          {{ m }}
        </button>
      </div>

      <!-- Compact Single-Line 2-Mode Switch: Map Remote vs Map Local -->
      <div class="grid grid-cols-2 gap-1.5 p-1 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
        <button
          type="button"
          class="h-8 px-2.5 rounded-lg text-[12.5px] font-semibold transition-colors cursor-pointer truncate"
          :class="
            uiMode === 'remote'
              ? 'bg-[var(--accent)] text-white shadow-sm'
              : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
          "
          :title="t('proxy.modeRemoteDesc')"
          @click="uiMode = 'remote'"
        >
          Map Remote · {{ t("proxy.modeRemoteTitle") }}
        </button>
        <button
          type="button"
          class="h-8 px-2.5 rounded-lg text-[12.5px] font-semibold transition-colors cursor-pointer truncate"
          :class="
            uiMode === 'local'
              ? 'bg-[var(--accent)] text-white shadow-sm'
              : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
          "
          :title="t('proxy.modeLocalDesc')"
          @click="uiMode = 'local'"
        >
          Map Local · {{ t("proxy.modeLocalTitle") }}
        </button>
      </div>

      <!-- Mode 1: Map Remote -->
      <div
        v-if="uiMode === 'remote'"
        class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2"
      >
        <div>
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">
            {{ t("proxy.mapRemoteTargetOptional") }}
          </label>
          <input
            v-model="draft.mapRemoteUrl"
            type="text"
            placeholder="https://api.prod.com/*  or  http://127.0.0.1:3000"
            class="w-full min-w-0 h-8.5 px-3 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12.5px] outline-none focus:border-[var(--accent)]"
          />
        </div>
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-1.5 text-[12px]">
          <label class="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg bg-[var(--bg-surface)]">
            <span class="truncate">{{ t("proxy.optRewriteHost") }}</span>
            <AppSwitch v-model="draft.rewriteHost" />
          </label>
          <label class="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg bg-[var(--bg-surface)]">
            <span class="truncate">{{ t("proxy.optRewriteCookie") }}</span>
            <AppSwitch v-model="draft.rewriteCookie" />
          </label>
          <label class="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg bg-[var(--bg-surface)] sm:col-span-2">
            <span class="truncate">{{ t("proxy.optSkipTls") }}</span>
            <AppSwitch v-model="draft.skipTlsVerify" />
          </label>
        </div>
      </div>

      <!-- Mode 2: Map Local (Quick Inline Mock + Optional Local File Override) -->
      <div
        v-else
        class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5"
      >
        <div class="grid grid-cols-[90px_minmax(0,1fr)] gap-2">
          <div class="min-w-0">
            <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.mockStatus") }}</label>
            <input
              v-model.number="draft.mockStatus"
              type="number"
              min="100"
              max="599"
              class="w-full min-w-0 h-8.5 px-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12.5px] outline-none"
            />
          </div>
          <div class="min-w-0 space-y-1.5">
            <label class="block text-[12px] text-[var(--text-muted)]">Content-Type</label>
            <select
              v-model="ctPreset"
              class="w-full min-w-0 h-8.5 px-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none"
              @change="onCtPresetChange"
            >
              <option v-for="ct in CONTENT_TYPE_PRESETS" :key="ct" :value="ct">
                {{ ct }}
              </option>
              <option :value="CUSTOM_CT_SENTINEL">{{ t("proxy.contentTypeCustom") }}</option>
            </select>
            <input
              v-if="ctPreset === CUSTOM_CT_SENTINEL"
              v-model="draft.mockContentType"
              type="text"
              placeholder="e.g. application/vnd.api+json"
              class="w-full min-w-0 h-8 px-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--accent)]/60 font-mono text-[12px] outline-none"
            />
          </div>
        </div>

        <!-- Optional Local File -->
        <div>
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">
            {{ t("proxy.mapLocalPathOptional") }}
          </label>
          <div class="flex items-center gap-1.5 min-w-0">
            <input
              v-model="draft.mapLocalPath"
              type="text"
              :placeholder="t('proxy.mapLocalPlaceholder')"
              class="flex-1 min-w-0 h-8.5 px-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none"
            />
            <AppButton size="xs" class="shrink-0 whitespace-nowrap" @click="pickLocalFile">
              <AppIcon name="folder" :size="13" /> {{ t("proxy.pickFile") }}
            </AppButton>
            <AppButton
              v-if="hasLocalFile"
              size="xs"
              variant="ghost"
              class="shrink-0"
              :title="t('common.clear')"
              @click="clearLocalFile"
            >
              <AppIcon name="close" :size="13" />
            </AppButton>
          </div>
        </div>

        <!-- Inline Mock Body Editor -->
        <div
          v-if="hasLocalFile"
          class="px-3 py-2 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[12px] text-[var(--text-muted)] flex items-center justify-between gap-2"
        >
          <span class="min-w-0">{{ t("proxy.localFileOverridesBody") }}</span>
          <AppButton size="xs" variant="ghost" class="shrink-0 whitespace-nowrap" @click="clearLocalFile">
            {{ t("proxy.switchToInlineMock") }}
          </AppButton>
        </div>

        <div v-else class="space-y-1">
          <div class="flex items-center justify-between">
            <label class="text-[12px] text-[var(--text-muted)]">{{ t("proxy.mockBody") }}</label>
            <AppButton size="xs" variant="ghost" @click="formatMockBody">
              {{ t("proxy.formatJson") }}
            </AppButton>
          </div>
          <textarea
            v-model="draft.mockBody"
            rows="6"
            class="w-full min-w-0 p-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] leading-relaxed outline-none focus:border-[var(--accent)]"
          />
        </div>
      </div>

      <!-- Common Options: CORS + Request/Response Header Operations (overflow-safe) -->
      <div class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5 overflow-hidden">
        <div class="flex items-center justify-between gap-3 pb-2 border-b border-[var(--border-subtle)]">
          <div class="min-w-0">
            <div class="text-[12.5px] font-semibold">{{ t("proxy.optAutoCors") }}</div>
            <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.optAutoCorsDesc") }}</div>
          </div>
          <AppSwitch v-model="draft.autoCors" class="shrink-0" />
        </div>

        <div class="flex flex-wrap items-center justify-between gap-2">
          <span class="text-[12.5px] font-semibold">{{ t("proxy.headerOpsTitleShort") }}</span>
          <div class="flex items-center gap-1.5 shrink-0">
            <AppButton size="xs" class="whitespace-nowrap" @click="addHeaderOp('request')">
              <AppIcon name="plus" :size="12" /> {{ t("proxy.addReqHeader") }}
            </AppButton>
            <AppButton size="xs" class="whitespace-nowrap" @click="addHeaderOp('response')">
              <AppIcon name="plus" :size="12" /> {{ t("proxy.addResHeader") }}
            </AppButton>
          </div>
        </div>

        <div v-if="draft.headerOps.length === 0" class="text-[12px] text-[var(--text-muted)] py-0.5">
          {{ t("proxy.headerOpsEmpty") }}
        </div>

        <div v-else class="space-y-1.5">
          <div
            v-for="(op, idx) in draft.headerOps"
            :key="idx"
            class="grid grid-cols-[72px_64px_minmax(0,1fr)_minmax(0,1fr)_24px] gap-1.5 items-center w-full"
          >
            <select
              v-model="op.target"
              class="w-full min-w-0 h-8 px-1 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[11.5px]"
            >
              <option value="request">{{ t("proxy.targetReq") }}</option>
              <option value="response">{{ t("proxy.targetRes") }}</option>
            </select>
            <select
              v-model="op.action"
              class="w-full min-w-0 h-8 px-1 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[11.5px]"
            >
              <option value="set">{{ t("proxy.opSet") }}</option>
              <option value="append">{{ t("proxy.opAppend") }}</option>
              <option value="remove">{{ t("proxy.opRemove") }}</option>
            </select>
            <input
              v-model="op.name"
              type="text"
              placeholder="Header Name"
              class="w-full min-w-0 h-8 px-2 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none"
            />
            <input
              v-model="op.value"
              type="text"
              :disabled="op.action === 'remove'"
              placeholder="Value"
              class="w-full min-w-0 h-8 px-2 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none disabled:opacity-40"
            />
            <button
              type="button"
              class="w-6 h-6 rounded-md flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--danger)] hover:bg-[var(--bg-hover)] cursor-pointer shrink-0"
              @click="removeHeaderOp(idx)"
            >
              <AppIcon name="close" :size="13" />
            </button>
          </div>
        </div>
      </div>

      <!-- Optional Delay & Error Injection (combinable with any rule or standalone) -->
      <div class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5 overflow-hidden">
        <button
          type="button"
          class="w-full flex items-center justify-between gap-2 text-left cursor-pointer"
          @click="faultExpanded = !faultExpanded"
        >
          <div class="flex items-center gap-2 min-w-0">
            <AppIcon name="zap" :size="14" class="text-[var(--warning)] shrink-0" />
            <span class="text-[12.5px] font-semibold truncate">{{ t("proxy.ruleFaultTitle") }}</span>
            <span
              v-if="faultDraft.enabled"
              class="px-1.5 py-0.5 rounded text-[10.5px] font-semibold bg-[var(--warning)]/18 text-[var(--warning)] shrink-0"
            >
              {{ faultSummaryText }}
            </span>
          </div>
          <span class="text-[11px] text-[var(--text-muted)] shrink-0">
            {{ faultExpanded ? t("proxy.collapse") : t("proxy.expand") }}
          </span>
        </button>

        <div v-if="faultExpanded" class="pt-2 border-t border-[var(--border-subtle)] space-y-2.5">
          <div class="flex items-center justify-between gap-3">
            <div class="min-w-0">
              <div class="text-[12px] font-medium">{{ t("proxy.ruleFaultEnable") }}</div>
              <div class="text-[11px] text-[var(--text-muted)]">{{ t("proxy.ruleFaultEnableDesc") }}</div>
            </div>
            <AppSwitch v-model="faultDraft.enabled" class="shrink-0" />
          </div>

          <template v-if="faultDraft.enabled">
            <!-- Delay (seconds, 2 decimals) -->
            <div class="flex items-center justify-between gap-3 px-2.5 py-2 rounded-lg bg-[var(--bg-surface)]">
              <div class="min-w-0">
                <div class="text-[12px] font-medium">{{ t("proxy.faultDelayLabel") }}</div>
                <div class="text-[11px] text-[var(--text-muted)]">{{ t("proxy.faultDelayHint") }}</div>
              </div>
              <div class="inline-flex items-center gap-1 shrink-0">
                <input
                  :value="faultDelayText"
                  type="text"
                  inputmode="decimal"
                  placeholder="0"
                  class="w-20 h-7.5 px-2 rounded-md bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12.5px] text-right outline-none focus:border-[var(--accent)]"
                  @input="onFaultDelayInput"
                  @blur="onFaultDelayBlur"
                />
                <span class="text-[12px] font-mono text-[var(--text-muted)]">s</span>
              </div>
            </div>

            <!-- Error Injection -->
            <div class="p-2.5 rounded-lg bg-[var(--bg-surface)] space-y-2">
              <div class="flex items-center justify-between gap-3">
                <span class="text-[12px] font-medium">{{ t("proxy.faultErrorLabel") }}</span>
                <AppSwitch v-model="faultDraft.errorEnabled" class="shrink-0" />
              </div>

              <template v-if="faultDraft.errorEnabled">
                <div class="flex items-center justify-between gap-3">
                  <span class="text-[11.5px] text-[var(--text-secondary)] shrink-0">{{ t("proxy.faultRateLabel") }}</span>
                  <div class="flex items-center gap-2 flex-1 max-w-[240px]">
                    <input
                      v-model.number="faultDraft.errorRatePct"
                      type="range"
                      min="0"
                      max="100"
                      step="1"
                      class="flex-1 accent-[var(--accent)] cursor-pointer"
                    />
                    <div class="inline-flex items-center gap-0.5 shrink-0">
                      <input
                        v-model.number="faultDraft.errorRatePct"
                        type="number"
                        min="0"
                        max="100"
                        class="w-13 h-7 px-1.5 rounded-md bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[11.5px] text-right outline-none"
                      />
                      <span class="text-[11.5px] font-mono text-[var(--text-muted)]">%</span>
                    </div>
                  </div>
                </div>

                <div class="grid grid-cols-3 gap-1 p-0.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
                  <button
                    v-for="mode in (['status', 'timeout', 'reset'] as const)"
                    :key="mode"
                    type="button"
                    class="h-7 px-2 rounded-md text-[11.5px] font-medium transition-colors cursor-pointer"
                    :class="
                      faultDraft.errorMode === mode
                        ? 'bg-[var(--danger)] text-white shadow-sm'
                        : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
                    "
                    @click="setFaultMode(mode)"
                  >
                    {{
                      mode === "status"
                        ? t("proxy.faultModeStatus")
                        : mode === "timeout"
                        ? t("proxy.faultModeTimeout")
                        : t("proxy.faultModeReset")
                    }}
                  </button>
                </div>

                <div v-if="faultDraft.errorMode === 'status'" class="space-y-1.5">
                  <div class="flex items-center justify-between gap-2">
                    <label class="text-[11.5px] text-[var(--text-secondary)]">{{ t("proxy.mockStatus") }}</label>
                    <input
                      v-model.number="faultDraft.errorStatus"
                      type="number"
                      min="100"
                      max="599"
                      class="w-20 h-7 px-2 rounded-md bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12px] text-right outline-none"
                    />
                  </div>
                  <textarea
                    v-model="faultDraft.errorBody"
                    rows="2"
                    placeholder='{"error":"MortisBox simulated error","status":503}'
                    class="w-full min-w-0 p-2 rounded-md bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[11.5px] leading-relaxed outline-none focus:border-[var(--accent)]"
                  />
                </div>

                <div v-else-if="faultDraft.errorMode === 'timeout'" class="flex items-center justify-between gap-2">
                  <span class="text-[11.5px] text-[var(--text-secondary)]">{{ t("proxy.faultTimeoutLabel") }}</span>
                  <div class="inline-flex items-center gap-1 shrink-0">
                    <input
                      :value="faultTimeoutText"
                      type="text"
                      inputmode="decimal"
                      placeholder="30"
                      class="w-20 h-7 px-2 rounded-md bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12px] text-right outline-none"
                      @input="onFaultTimeoutInput"
                      @blur="onFaultTimeoutBlur"
                    />
                    <span class="text-[11.5px] font-mono text-[var(--text-muted)]">s</span>
                  </div>
                </div>

                <div v-else class="text-[11.5px] text-[var(--text-muted)]">
                  {{ t("proxy.faultResetDesc") }}
                </div>
              </template>
            </div>
          </template>
        </div>
      </div>
    </div>

    <template #footer>
      <AppButton size="sm" @click="emit('close')">{{ t("common.cancel") }}</AppButton>
      <AppButton
        size="sm"
        variant="primary"
        :disabled="!draft.matchPattern.trim()"
        @click="handleSave"
      >
        {{ t("common.save") }}
      </AppButton>
    </template>
  </AppModal>
</template>
