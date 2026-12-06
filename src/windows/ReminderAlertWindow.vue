<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api } from "@/api/tauri";
import { useI18n } from "@/i18n";
import { startRingtoneLoop, stopRingtone } from "@/utils/sound";
import type { ReminderItem } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";

const props = defineProps<{
  reminderId: string;
  title: string;
  description: string;
}>();

const { t } = useI18n();
const item = ref<ReminderItem | null>(null);
const muted = ref(false);

function muteSound() {
  muted.value = true;
  stopRingtone();
}

async function startDrag() {
  await getCurrentWindow().startDragging();
}

async function closeWindow() {
  stopRingtone();
  try {
    await getCurrentWindow().destroy();
  } catch {
    await getCurrentWindow().close();
  }
}

async function snooze(minutes: number) {
  stopRingtone();
  try {
    if (props.reminderId) {
      await api.snoozeReminder(props.reminderId, minutes);
    }
  } catch {
    // Always close the popup even if the reminder was already deleted
  } finally {
    await closeWindow();
  }
}

async function dismissAlert() {
  // Backend scheduler already advanced recurring reminders to their next pending slot
  // (and marked one-off reminders as done) before opening this alert window.
  await closeWindow();
}

async function openLinkedNote() {
  const noteId = item.value?.noteId;
  if (!noteId) return;
  stopRingtone();
  try {
    await api.openNoteInMainWindow(noteId);
  } catch {
    // ignore
  }
  await closeWindow();
}

function onKeyDown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    void dismissAlert();
  }
}

onMounted(async () => {
  window.addEventListener("keydown", onKeyDown);
  try {
    const settings = await api.getSettings();
    if (settings.reminders.soundEnabled) {
      startRingtoneLoop(
        settings.reminders.ringtone,
        settings.reminders.customRingtonePath,
        5
      );
    }
    const all = await api.listReminders("all");
    item.value = all.find((r) => r.id === props.reminderId) ?? null;
  } catch {
    // ignore
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown);
  stopRingtone();
});
</script>

<template>
  <div class="w-full h-full app-surface border border-[var(--accent)]/60 rounded-2xl p-4 flex flex-col justify-between shadow-2xl overflow-hidden">
    <div class="space-y-2">
      <div
        class="flex items-center justify-between gap-2 cursor-move"
        @mousedown.left="startDrag"
      >
        <div class="flex items-center gap-1.5 text-[var(--accent)] text-[13px] font-semibold">
          <span class="w-2 h-2 rounded-full bg-[var(--accent)] animate-pulse" />
          <AppIcon name="bell" :size="15" />
          <span>{{ t("alert.header") }}</span>
        </div>
        <div class="flex items-center gap-1" @mousedown.stop>
          <button
            v-if="!muted"
            type="button"
            :title="t('common.mute')"
            class="px-2 py-0.5 rounded-md text-[12px] bg-[var(--bg-elevated)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
            @click="muteSound"
          >
            {{ t("common.mute") }}
          </button>
          <button
            type="button"
            :title="t('common.close')"
            class="p-1 rounded-md hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
            @click="dismissAlert"
          >
            <AppIcon name="close" :size="14" />
          </button>
        </div>
      </div>

      <h2 class="text-[15.5px] font-bold text-[var(--text-primary)] line-clamp-2 leading-snug">
        {{ item?.title || props.title || t("alert.defaultTitle") }}
      </h2>
      <p
        v-if="item?.description || props.description"
        class="text-[13px] text-[var(--text-secondary)] line-clamp-2"
      >
        {{ item?.description || props.description }}
      </p>
    </div>

    <div class="flex items-center justify-between gap-1.5 pt-2.5 border-t border-[var(--border-subtle)]">
      <div class="flex items-center gap-1">
        <AppButton size="xs" @click="snooze(5)">{{ t("alert.snooze5") }}</AppButton>
        <AppButton size="xs" @click="snooze(15)">{{ t("alert.snooze15") }}</AppButton>
        <AppButton size="xs" @click="snooze(30)">{{ t("alert.snooze30") }}</AppButton>
      </div>
      <div class="flex items-center gap-1.5">
        <AppButton v-if="item?.noteId" size="xs" variant="ghost" @click="openLinkedNote">
          <AppIcon name="note" :size="13" /> {{ t("alert.openNote") }}
        </AppButton>
        <AppButton size="xs" variant="primary" @click="dismissAlert">
          <AppIcon name="check" :size="13" /> {{ t("alert.gotIt") }}
        </AppButton>
      </div>
    </div>
  </div>
</template>
