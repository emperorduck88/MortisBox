<script setup lang="ts">
import { ref, watch } from "vue";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { useI18n } from "@/i18n";
import type { ProxyHeaderOp, ProxyRule, ProxyRuleGroup } from "@/types/models";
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

const draft = ref<ProxyRule>(createBlankRule("default"));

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
    mockContentType: "application/json; charset=utf-8",
    mockBody: '{\n  "code": 0,\n  "data": {}\n}',
    mapLocalPath: "",
    createdAt: 0,
    updatedAt: 0,
  };
}

watch(
  () => [props.open, props.rule, props.defaultGroupId] as const,
  ([isOpen, r, gid]) => {
    if (!isOpen) return;
    if (r) {
      draft.value = JSON.parse(JSON.stringify(r)) as ProxyRule;
    } else {
      draft.value = createBlankRule(gid || props.groups[0]?.id || "default");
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
  emit("save", {
    ...draft.value,
    name: draft.value.name.trim() || draft.value.matchPattern.trim(),
    matchPattern: draft.value.matchPattern.trim(),
    mapRemoteUrl: draft.value.mapRemoteUrl.trim(),
    headerOps: cleanedOps,
  });
}
</script>

<template>
  <AppModal
    :open="props.open"
    :title="draft.id ? t('proxy.editRule') : t('proxy.newRule')"
    max-width="660px"
    @close="emit('close')"
  >
    <div class="space-y-3.5 text-[13px] max-h-[68vh] overflow-y-auto pr-1">
      <!-- Name & Group -->
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <div>
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.ruleName") }}</label>
          <input
            v-model="draft.name"
            type="text"
            :placeholder="t('proxy.ruleNamePlaceholder')"
            class="w-full h-9 px-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px] outline-none focus:border-[var(--accent)]"
          />
        </div>
        <div>
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.ruleGroup") }}</label>
          <select
            v-model="draft.groupId"
            class="w-full h-9 px-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px] outline-none"
          >
            <option v-for="g in props.groups" :key="g.id" :value="g.id">{{ g.name }}</option>
          </select>
        </div>
      </div>

      <!-- Rule Kind Tabs -->
      <div>
        <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.ruleKind") }}</label>
        <div class="grid grid-cols-4 gap-1.5">
          <button
            v-for="k in (['map_remote', 'header', 'mock', 'map_local'] as const)"
            :key="k"
            type="button"
            class="h-8.5 rounded-lg border text-[12.5px] font-medium transition-colors cursor-pointer"
            :class="
              draft.ruleKind === k
                ? 'bg-[var(--accent-soft)] border-[var(--accent)] text-[var(--accent)]'
                : 'bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
            "
            @click="draft.ruleKind = k"
          >
            {{ t(`proxy.kind.${k}`) }}
          </button>
        </div>
      </div>

      <!-- URL Match Pattern -->
      <div class="grid grid-cols-[1fr_115px] gap-2">
        <div>
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.matchPattern") }}</label>
          <input
            v-model="draft.matchPattern"
            type="text"
            placeholder="http://localhost:5173/api/*  or  https://api.prod.com/*"
            class="w-full h-9 px-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12.5px] outline-none focus:border-[var(--accent)]"
          />
        </div>
        <div>
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.matchType") }}</label>
          <select
            v-model="draft.matchType"
            class="w-full h-9 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[12.5px] outline-none"
          >
            <option value="wildcard">{{ t("proxy.matchWildcard") }}</option>
            <option value="contains">{{ t("proxy.matchContains") }}</option>
            <option value="regex">{{ t("proxy.matchRegex") }}</option>
          </select>
        </div>
      </div>

      <!-- HTTP Methods -->
      <div>
        <label class="block text-[12px] text-[var(--text-muted)] mb-1">
          {{ t("proxy.methodsHint") }}
        </label>
        <div class="flex flex-wrap gap-1.5">
          <button
            v-for="m in ALL_METHODS"
            :key="m"
            type="button"
            class="px-2 py-0.5 rounded-md text-[11.5px] font-mono border cursor-pointer transition-colors"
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
      </div>

      <!-- Map Remote Target & Options -->
      <div
        v-if="draft.ruleKind === 'map_remote'"
        class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5"
      >
        <div>
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.mapRemoteTarget") }}</label>
          <input
            v-model="draft.mapRemoteUrl"
            type="text"
            placeholder="https://api.prod.com/*  or  http://127.0.0.1:3000"
            class="w-full h-9 px-3 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12.5px] outline-none focus:border-[var(--accent)]"
          />
        </div>
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-2 pt-1 text-[12.5px]">
          <label class="flex items-center justify-between gap-2 p-2 rounded-lg bg-[var(--bg-surface)]">
            <span>{{ t("proxy.optRewriteHost") }}</span>
            <AppSwitch v-model="draft.rewriteHost" />
          </label>
          <label class="flex items-center justify-between gap-2 p-2 rounded-lg bg-[var(--bg-surface)]">
            <span>{{ t("proxy.optRewriteCookie") }}</span>
            <AppSwitch v-model="draft.rewriteCookie" />
          </label>
          <label class="flex items-center justify-between gap-2 p-2 rounded-lg bg-[var(--bg-surface)]">
            <span>{{ t("proxy.optAutoCors") }}</span>
            <AppSwitch v-model="draft.autoCors" />
          </label>
          <label class="flex items-center justify-between gap-2 p-2 rounded-lg bg-[var(--bg-surface)]">
            <span>{{ t("proxy.optSkipTls") }}</span>
            <AppSwitch v-model="draft.skipTlsVerify" />
          </label>
        </div>
      </div>

      <!-- Auto-CORS shortcut for Header / Mock / Map Local -->
      <div
        v-if="draft.ruleKind !== 'map_remote'"
        class="flex items-center justify-between p-2.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
      >
        <div>
          <div class="text-[13px] font-medium">{{ t("proxy.optAutoCors") }}</div>
          <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.optAutoCorsDesc") }}</div>
        </div>
        <AppSwitch v-model="draft.autoCors" />
      </div>

      <!-- Mock Response -->
      <div
        v-if="draft.ruleKind === 'mock'"
        class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5"
      >
        <div class="grid grid-cols-[110px_1fr] gap-2">
          <div>
            <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.mockStatus") }}</label>
            <input
              v-model.number="draft.mockStatus"
              type="number"
              min="100"
              max="599"
              class="w-full h-8.5 px-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12.5px] outline-none"
            />
          </div>
          <div>
            <label class="block text-[12px] text-[var(--text-muted)] mb-1">Content-Type</label>
            <input
              v-model="draft.mockContentType"
              type="text"
              class="w-full h-8.5 px-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12.5px] outline-none"
            />
          </div>
        </div>
        <div>
          <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.mockBody") }}</label>
          <textarea
            v-model="draft.mockBody"
            rows="6"
            class="w-full p-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] leading-relaxed outline-none focus:border-[var(--accent)]"
          />
        </div>
      </div>

      <!-- Map Local File -->
      <div
        v-if="draft.ruleKind === 'map_local'"
        class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5"
      >
        <label class="block text-[12px] text-[var(--text-muted)]">{{ t("proxy.mapLocalPath") }}</label>
        <div class="flex items-center gap-2">
          <input
            v-model="draft.mapLocalPath"
            type="text"
            placeholder="D:\project\dist\app.js"
            class="flex-1 h-8.5 px-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12.5px] outline-none"
          />
          <AppButton size="xs" @click="pickLocalFile">
            <AppIcon name="folder" :size="13" /> {{ t("proxy.pickFile") }}
          </AppButton>
        </div>
        <p class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.mapLocalHint") }}</p>
      </div>

      <!-- Header Rewrite Operations (available for every rule kind so Map Remote can also inject headers!) -->
      <div class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2">
        <div class="flex items-center justify-between gap-2">
          <span class="text-[12.5px] font-semibold">{{ t("proxy.headerOpsTitle") }}</span>
          <div class="flex items-center gap-1.5">
            <AppButton size="xs" @click="addHeaderOp('request')">
              <AppIcon name="plus" :size="12" /> {{ t("proxy.addReqHeader") }}
            </AppButton>
            <AppButton size="xs" @click="addHeaderOp('response')">
              <AppIcon name="plus" :size="12" /> {{ t("proxy.addResHeader") }}
            </AppButton>
          </div>
        </div>
        <div v-if="draft.headerOps.length === 0" class="text-[12px] text-[var(--text-muted)] py-1">
          {{ t("proxy.headerOpsEmpty") }}
        </div>
        <div
          v-for="(op, idx) in draft.headerOps"
          :key="idx"
          class="grid grid-cols-[78px_74px_1fr_1fr_28px] gap-1.5 items-center"
        >
          <select
            v-model="op.target"
            class="h-8 px-1.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[11.5px]"
          >
            <option value="request">{{ t("proxy.targetReq") }}</option>
            <option value="response">{{ t("proxy.targetRes") }}</option>
          </select>
          <select
            v-model="op.action"
            class="h-8 px-1.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[11.5px]"
          >
            <option value="set">{{ t("proxy.opSet") }}</option>
            <option value="append">{{ t("proxy.opAppend") }}</option>
            <option value="remove">{{ t("proxy.opRemove") }}</option>
          </select>
          <input
            v-model="op.name"
            type="text"
            placeholder="Header Name"
            class="h-8 px-2 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none"
          />
          <input
            v-model="op.value"
            type="text"
            :disabled="op.action === 'remove'"
            placeholder="Value"
            class="h-8 px-2 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none disabled:opacity-40"
          />
          <button
            type="button"
            class="w-7 h-7 rounded-lg flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--danger)] hover:bg-[var(--bg-hover)] cursor-pointer"
            @click="removeHeaderOp(idx)"
          >
            <AppIcon name="close" :size="13" />
          </button>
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
