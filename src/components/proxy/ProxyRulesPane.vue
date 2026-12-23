<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "@/i18n";
import { describeFaultBrief } from "@/utils/faultFormat";
import type { ProxyRule, ProxyRuleGroup } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppSwitch from "@/components/ui/AppSwitch.vue";

const props = defineProps<{
  groups: ProxyRuleGroup[];
  rules: ProxyRule[];
  selectedGroupId: string;
}>();

const emit = defineEmits<{
  selectGroup: [id: string];
  createGroup: [name: string];
  toggleGroup: [group: ProxyRuleGroup, enabled: boolean];
  deleteGroup: [id: string];
  createRule: [groupId: string];
  editRule: [rule: ProxyRule];
  toggleRule: [rule: ProxyRule, enabled: boolean];
  deleteRule: [id: string];
}>();

const { t } = useI18n();
const newGroupName = ref("");

const currentGroup = computed(
  () => props.groups.find((g) => g.id === props.selectedGroupId) || props.groups[0] || null
);

const groupRules = computed(() => {
  const gid = currentGroup.value?.id;
  if (!gid) return [];
  return props.rules.filter((r) => r.groupId === gid);
});

function handleAddGroup() {
  const name = newGroupName.value.trim();
  if (!name) return;
  emit("createGroup", name);
  newGroupName.value = "";
}

function ruleBadgeLabel(rule: ProxyRule): string {
  if (rule.ruleKind === "fault") {
    return t("proxy.kind.fault");
  }
  if (rule.ruleKind === "map_local" || rule.ruleKind === "mock") {
    return "Map Local";
  }
  return "Map Remote";
}

function summarizeRule(rule: ProxyRule): string {
  const tags: string[] = [];
  if (rule.ruleKind === "map_remote" && rule.mapRemoteUrl) {
    tags.push(`→ ${rule.mapRemoteUrl}`);
    if (rule.rewriteHost) tags.push("Host");
    if (rule.rewriteCookie) tags.push("Cookie");
  } else if (rule.ruleKind === "mock") {
    tags.push(`Mock ${rule.mockStatus}`);
  } else if (rule.ruleKind === "map_local") {
    tags.push(`File: ${rule.mapLocalPath || "?"}`);
  }
  if (rule.autoCors) tags.push("CORS");
  if (rule.headerOps.length > 0) {
    tags.push(`${rule.headerOps.length} Header`);
  }
  if (rule.fault?.enabled) {
    const faultBrief = describeFaultBrief(rule.fault, {
      timeout: t("proxy.faultModeTimeout"),
      reset: t("proxy.faultModeReset"),
    });
    tags.push(faultBrief || t("proxy.faultBypassBadge"));
  }
  return tags.join(" · ");
}
</script>

<template>
  <div class="h-full grid grid-cols-[220px_1fr] gap-3 min-h-0">
    <!-- Left: Rule Groups (Profiles) -->
    <div class="panel-card p-3 flex flex-col min-h-0">
      <div class="text-[12.5px] font-semibold text-[var(--text-secondary)] mb-2">
        {{ t("proxy.ruleGroupsTitle") }}
      </div>
      <div class="flex-1 overflow-y-auto space-y-1.5 min-h-0 pr-0.5">
        <div
          v-for="g in props.groups"
          :key="g.id"
          class="p-2 rounded-xl border transition-colors cursor-pointer flex items-center justify-between gap-2"
          :class="
            currentGroup?.id === g.id
              ? 'bg-[var(--accent-soft)] border-[var(--accent)]/50'
              : 'bg-[var(--bg-elevated)] border-transparent hover:bg-[var(--bg-hover)]'
          "
          @click="emit('selectGroup', g.id)"
        >
          <div class="min-w-0 flex-1">
            <div class="text-[13px] font-medium truncate">{{ g.name }}</div>
            <div class="text-[11px] text-[var(--text-muted)]">
              {{ props.rules.filter((r) => r.groupId === g.id).length }} {{ t("proxy.rulesUnit") }}
            </div>
          </div>
          <div class="flex items-center gap-1 shrink-0" @click.stop>
            <AppSwitch
              :model-value="g.enabled"
              @update:model-value="emit('toggleGroup', g, $event)"
            />
            <button
              v-if="props.groups.length > 1"
              type="button"
              class="w-6 h-6 rounded-md flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--danger)] cursor-pointer"
              :title="t('common.delete')"
              @click="emit('deleteGroup', g.id)"
            >
              <AppIcon name="trash" :size="12" />
            </button>
          </div>
        </div>
      </div>

      <div class="pt-2.5 mt-2 border-t border-[var(--border-subtle)] flex items-center gap-1.5">
        <input
          v-model="newGroupName"
          type="text"
          :placeholder="t('proxy.newGroupPlaceholder')"
          class="flex-1 min-w-0 h-8 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[12px] outline-none focus:border-[var(--accent)]"
          @keydown.enter="handleAddGroup"
        />
        <AppButton size="xs" @click="handleAddGroup">
          <AppIcon name="plus" :size="13" />
        </AppButton>
      </div>
    </div>

    <!-- Right: Rules in selected group -->
    <div class="panel-card p-3.5 flex flex-col min-h-0">
      <div class="flex items-center justify-between gap-2 pb-2.5 border-b border-[var(--border-subtle)]">
        <div class="min-w-0">
          <div class="text-[14.5px] font-semibold truncate">
            {{ currentGroup?.name || t("proxy.ruleGroupsTitle") }}
          </div>
          <div class="text-[12px] text-[var(--text-muted)]">
            {{ t("proxy.rulesSubtitle") }}
          </div>
        </div>
        <AppButton
          size="xs"
          variant="primary"
          :disabled="!currentGroup"
          @click="currentGroup && emit('createRule', currentGroup.id)"
        >
          <AppIcon name="plus" :size="13" /> {{ t("proxy.newRule") }}
        </AppButton>
      </div>

      <div class="flex-1 overflow-y-auto pt-2.5 space-y-2 min-h-0 pr-0.5">
        <div
          v-if="groupRules.length === 0"
          class="h-44 flex flex-col items-center justify-center text-[var(--text-muted)] text-[13px] gap-2"
        >
          <AppIcon name="sliders" :size="24" class="opacity-45" />
          <div>{{ t("proxy.noRulesYet") }}</div>
        </div>

        <div
          v-for="rule in groupRules"
          :key="rule.id"
          class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-start justify-between gap-3"
          :class="{ 'opacity-55': !rule.enabled || !currentGroup?.enabled }"
        >
          <div class="min-w-0 flex-1 space-y-1">
            <div class="flex items-center gap-2 flex-wrap">
              <span class="px-1.5 py-0.5 rounded text-[10.5px] font-semibold bg-[var(--accent-soft)] text-[var(--accent)]">
                {{ ruleBadgeLabel(rule) }}
              </span>
              <span class="font-semibold text-[13.5px] truncate">{{ rule.name }}</span>
              <span
                v-if="rule.methods.length > 0"
                class="text-[11px] font-mono text-[var(--text-muted)]"
              >
                [{{ rule.methods.join(", ") }}]
              </span>
            </div>
            <div class="font-mono text-[12px] text-[var(--text-primary)] truncate selectable">
              {{ rule.matchPattern }}
            </div>
            <div class="text-[11.5px] text-[var(--text-muted)] truncate">
              {{ summarizeRule(rule) }}
            </div>
          </div>

          <div class="flex items-center gap-1.5 shrink-0 pt-0.5">
            <AppSwitch
              :model-value="rule.enabled"
              @update:model-value="emit('toggleRule', rule, $event)"
            />
            <AppButton size="xs" variant="ghost" @click="emit('editRule', rule)">
              <AppIcon name="edit" :size="13" />
            </AppButton>
            <AppButton size="xs" variant="ghost" @click="emit('deleteRule', rule.id)">
              <AppIcon name="trash" :size="13" class="text-[var(--danger)]" />
            </AppButton>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
