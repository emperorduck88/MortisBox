<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, safeListen } from "@/api/tauri";
import { useAppStore } from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import { formatDateTime } from "@/utils/format";
import { playRingtone } from "@/utils/sound";
import type { ReminderItem, RepeatRule } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import DateTimePicker from "@/components/ui/DateTimePicker.vue";

const props = defineProps<{
  draftTitle?: string;
  draftNoteId?: string | null;
}>();

const appStore = useAppStore();
const toast = useToastStore();
const { t } = useI18n();

const reminders = ref<ReminderItem[]>([]);
const filterTab = ref<"active" | "done">("active");

const title = ref(props.draftTitle || "");
watch(
  () => props.draftTitle,
  (val) => {
    if (val) title.value = val;
  }
);
const description = ref("");
const triggerInput = ref(defaultLocalDateTime(30));
const repeatRule = ref<RepeatRule>("none");
const intervalMinutes = ref(60);
let unlisten: (() => void) | null = null;

function defaultLocalDateTime(addMinutes: number): string {
  const d = new Date(Date.now() + addMinutes * 60_000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(
    d.getHours()
  )}:${pad(d.getMinutes())}`;
}

const visibleReminders = computed(() =>
  reminders.value.filter((r) =>
    filterTab.value === "done" ? r.status === "done" : r.status !== "done"
  )
);

const repeatLabels = computed<Record<RepeatRule, string>>(() => ({
  none: t("reminders.repeatNone"),
  daily: t("reminders.repeatDaily"),
  workday: t("reminders.repeatWorkday"),
  weekly: t("reminders.repeatWeekly"),
  monthly: t("reminders.repeatMonthly"),
  interval: t("reminders.repeatIntervalTag"),
}));

async function refresh() {
  try {
    reminders.value = await api.listReminders("all");
  } catch {
    reminders.value = [];
  }
}

onMounted(async () => {
  await refresh();
  unlisten = await safeListen("reminders-updated", () => {
    void refresh();
  });
});

onBeforeUnmount(() => {
  unlisten?.();
});

async function createReminder() {
  const trimmed = title.value.trim();
  if (!trimmed) {
    toast.warning(t("reminders.warnTitle"));
    return;
  }
  const ts = new Date(triggerInput.value).getTime();
  if (!Number.isFinite(ts)) {
    toast.warning(t("reminders.warnTime"));
    return;
  }
  try {
    await api.upsertReminder({
      title: trimmed,
      description: description.value.trim(),
      noteId: props.draftNoteId ?? null,
      triggerAt: ts,
      repeatRule: repeatRule.value,
      intervalMinutes: intervalMinutes.value,
      isStrongAlert: true,
    });
    title.value = "";
    description.value = "";
    triggerInput.value = defaultLocalDateTime(30);
    toast.success(t("reminders.created"));
    await refresh();
  } catch (err) {
    toast.error(t("reminders.createFailed", { err: String(err) }));
  }
}

async function handleSnooze(item: ReminderItem, mins: number) {
  await api.snoozeReminder(item.id, mins);
  toast.info(t("reminders.snoozed", { n: mins }));
  await refresh();
}

async function handleComplete(item: ReminderItem) {
  await api.completeReminder(item.id);
  await refresh();
}

async function handleDelete(item: ReminderItem) {
  await api.deleteReminder(item.id);
  await refresh();
}

function testSound() {
  void playRingtone(
    appStore.settings.reminders.ringtone,
    appStore.settings.reminders.customRingtonePath
  );
}
</script>

<template>
  <div class="h-full flex flex-col gap-4 min-h-0">
    <!-- Page Title -->
    <div class="flex items-center justify-between">
      <h1 class="text-[20px] font-bold tracking-tight text-[var(--text-primary)]">
        {{ t("reminders.title") }}
      </h1>
      <AppButton size="xs" variant="ghost" @click="testSound">
        <AppIcon name="volume" :size="14" /> {{ t("reminders.testSound") }}
      </AppButton>
    </div>

    <!-- Quick create card -->
    <div class="panel-card p-4 space-y-3">
      <div class="flex items-center gap-2.5">
        <input
          v-model="title"
          type="text"
          :placeholder="t('reminders.inputPlaceholder')"
          class="flex-1 h-9 px-3 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)] text-[14px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)]"
          @keydown.enter="createReminder"
        />
        <AppButton variant="primary" size="sm" @click="createReminder">
          <AppIcon name="plus" :size="14" /> {{ t("reminders.add") }}
        </AppButton>
      </div>

      <div class="flex flex-wrap items-center gap-2.5 text-[13px]">
        <DateTimePicker v-model="triggerInput" />

        <select
          v-model="repeatRule"
          class="h-8.5 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px]"
        >
          <option value="none">{{ t("reminders.repeatNone") }}</option>
          <option value="daily">{{ t("reminders.repeatDaily") }}</option>
          <option value="workday">{{ t("reminders.repeatWorkday") }}</option>
          <option value="weekly">{{ t("reminders.repeatWeekly") }}</option>
          <option value="monthly">{{ t("reminders.repeatMonthly") }}</option>
          <option value="interval">{{ t("reminders.repeatInterval") }}</option>
        </select>

        <div v-if="repeatRule === 'interval'" class="inline-flex items-center gap-1.5">
          <span class="text-[var(--text-secondary)]">{{ t("reminders.everyPrefix") }}</span>
          <input
            v-model.number="intervalMinutes"
            type="number"
            min="1"
            max="1440"
            class="w-18 h-8.5 px-2 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px] font-mono"
          />
          <span class="text-[var(--text-secondary)]">{{ t("reminders.minutesSuffix") }}</span>
        </div>
      </div>
    </div>

    <!-- Filter tabs -->
    <div class="flex items-center gap-2">
      <button
        type="button"
        class="px-3 py-1.5 rounded-lg text-[13px] cursor-pointer transition-colors"
        :class="
          filterTab === 'active'
            ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-semibold'
            : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
        "
        @click="filterTab = 'active'"
      >
        {{ t("reminders.tabActive", { n: reminders.filter((r) => r.status !== "done").length }) }}
      </button>
      <button
        type="button"
        class="px-3 py-1.5 rounded-lg text-[13px] cursor-pointer transition-colors"
        :class="
          filterTab === 'done'
            ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-semibold'
            : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
        "
        @click="filterTab = 'done'"
      >
        {{ t("reminders.tabDone", { n: reminders.filter((r) => r.status === "done").length }) }}
      </button>
    </div>

    <!-- Reminder list -->
    <div class="flex-1 overflow-y-auto space-y-2.5 pr-1">
      <div
        v-if="visibleReminders.length === 0"
        class="h-44 flex flex-col items-center justify-center text-[var(--text-muted)] gap-2"
      >
        <AppIcon name="bell" :size="30" class="opacity-45" />
        <span class="text-[14px]">{{ t("reminders.empty") }}</span>
      </div>

      <div
        v-for="item in visibleReminders"
        :key="item.id"
        class="panel-card p-3.5 flex items-center justify-between gap-3.5 hover:border-[var(--border-strong)] transition-colors"
      >
        <div class="min-w-0 flex-1">
          <div class="flex items-center gap-2">
            <span
              class="text-[14.5px] font-semibold truncate"
              :class="item.status === 'done' ? 'line-through text-[var(--text-muted)]' : 'text-[var(--text-primary)]'"
            >
              {{ item.title }}
            </span>
            <span
              v-if="item.repeatRule !== 'none'"
              class="px-2 py-0.5 rounded-md text-[11.5px] bg-[var(--bg-elevated)] text-[var(--text-secondary)] shrink-0"
            >
              {{
                item.repeatRule === "interval"
                  ? t("reminders.everyNMin", { n: item.intervalMinutes })
                  : repeatLabels[item.repeatRule]
              }}
            </span>
          </div>
          <div class="text-[12.5px] text-[var(--text-muted)] mt-1 font-mono">
            {{ formatDateTime(item.triggerAt) }}
            <span
              v-if="item.status !== 'done' && item.triggerAt < Date.now()"
              class="text-[var(--danger)] ml-2 font-sans font-medium"
            >
              {{ t("reminders.overdue") }}
            </span>
          </div>
        </div>

        <div class="flex items-center gap-1.5 shrink-0">
          <AppButton
            v-if="item.noteId"
            size="xs"
            variant="ghost"
            :title="t('reminders.openNote')"
            @click="appStore.openNoteById(item.noteId)"
          >
            <AppIcon name="note" :size="13" /> {{ t("reminders.openNote") }}
          </AppButton>
          <template v-if="item.status !== 'done'">
            <AppButton size="xs" variant="ghost" @click="handleSnooze(item, 10)">
              {{ t("reminders.snooze10") }}
            </AppButton>
            <AppButton size="xs" @click="handleComplete(item)">
              <AppIcon name="check" :size="13" /> {{ t("reminders.done") }}
            </AppButton>
          </template>
          <AppButton size="xs" variant="ghost" @click="handleDelete(item)">
            <AppIcon name="trash" :size="13" />
          </AppButton>
        </div>
      </div>
    </div>
  </div>
</template>
