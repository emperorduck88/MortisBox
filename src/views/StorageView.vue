<script setup lang="ts">
import { onMounted, ref } from "vue";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { api } from "@/api/tauri";
import { useI18n, type MessageKey } from "@/i18n";
import { useAppStore } from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { formatBytes } from "@/utils/format";
import type { FolderUsage, StorageSummary } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";

const appStore = useAppStore();
const toast = useToastStore();
const { t } = useI18n();
const summary = ref<StorageSummary | null>(null);
const busyKey = ref<string | null>(null);

const KNOWN_FOLDERS = new Set([
  "temp",
  "thumbs",
  "clipboard",
  "notes",
  "screenshots",
  "recordings",
  "audio",
  "models",
  "config",
]);

function folderLabel(folder: FolderUsage): string {
  if (KNOWN_FOLDERS.has(folder.key)) {
    return t(`storage.folder.${folder.key}` as MessageKey);
  }
  return folder.label;
}

async function refresh() {
  try {
    summary.value = await api.getStorageSummary();
  } catch {
    summary.value = null;
  }
}

onMounted(() => {
  void refresh();
});

function ratioPercent(bytes: number): number {
  if (!summary.value || summary.value.totalBytes <= 0) return 0;
  return Math.max(2, Math.round((bytes / summary.value.totalBytes) * 100));
}

async function handleOpenFolder(absPath: string) {
  try {
    await api.openFolderInExplorer(absPath);
  } catch (err) {
    toast.error(t("storage.openFailed", { err: String(err) }));
  }
}

async function handleClean(key: string, label: string) {
  busyKey.value = key;
  try {
    const freed = await api.cleanFolder(key);
    toast.success(t("storage.cleaned", { label, size: formatBytes(freed) }));
    await refresh();
  } catch (err) {
    toast.error(t("storage.cleanFailed", { err: String(err) }));
  } finally {
    busyKey.value = null;
  }
}

async function handleChangeRoot() {
  try {
    const dir = await openFileDialog({ directory: true, multiple: false });
    if (!dir || Array.isArray(dir)) return;
    appStore.storageInit = await api.setDataRoot(dir, true);
    toast.success(t("storage.migrated"));
    await refresh();
  } catch (err) {
    toast.error(t("storage.migrateFailed", { err: String(err) }));
  }
}
</script>

<template>
  <div class="h-full overflow-y-auto space-y-4 pr-1 pb-4">
    <h1 class="text-[20px] font-bold tracking-tight text-[var(--text-primary)]">
      {{ t("storage.title") }}
    </h1>

    <!-- Data Root Overview -->
    <div class="panel-card p-4 flex items-center justify-between gap-4">
      <div class="min-w-0">
        <div class="flex items-center gap-2.5">
          <span class="text-[14.5px] font-semibold">{{ t("storage.rootLabel") }}</span>
          <span
            class="px-2 py-0.5 rounded-md text-[11.5px] font-medium"
            :class="
              summary?.isPortable
                ? 'bg-[var(--success)]/15 text-[var(--success)]'
                : 'bg-[var(--accent-soft)] text-[var(--accent)]'
            "
          >
            {{ summary?.isPortable ? t("storage.portable") : t("storage.customDir") }}
          </span>
        </div>
        <div class="text-[12.5px] text-[var(--text-muted)] font-mono truncate mt-1.5 selectable">
          {{ summary?.dataRoot || t("storage.notLoaded") }}
        </div>
      </div>

      <div class="flex items-center gap-2 shrink-0">
        <div class="text-right mr-2">
          <div class="text-[16px] font-bold font-mono">{{ formatBytes(summary?.totalBytes || 0) }}</div>
          <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("storage.totalUsed") }}</div>
        </div>
        <AppButton
          v-if="summary"
          size="xs"
          @click="handleOpenFolder(summary.dataRoot)"
        >
          <AppIcon name="folder" :size="13" /> {{ t("common.open") }}
        </AppButton>
        <AppButton size="xs" variant="primary" @click="handleChangeRoot">
          {{ t("storage.changeDir") }}
        </AppButton>
      </div>
    </div>

    <!-- Folder breakdown -->
    <div class="space-y-2.5">
      <div
        v-for="folder in summary?.folders || []"
        :key="folder.key"
        class="panel-card p-3.5 space-y-2.5"
      >
        <div class="flex items-center justify-between gap-2">
          <div>
            <span class="text-[14px] font-semibold">{{ folderLabel(folder) }}</span>
            <span class="text-[12.5px] font-mono text-[var(--text-muted)] ml-2">
              {{ folder.relPath }}/
            </span>
          </div>
          <div class="flex items-center gap-2">
            <span class="text-[13.5px] font-mono font-semibold">
              {{ formatBytes(folder.bytes) }}
            </span>
            <span class="text-[12px] text-[var(--text-muted)]">
              {{ t("storage.fileCount", { n: folder.fileCount }) }}
            </span>
            <AppButton size="xs" variant="ghost" @click="handleOpenFolder(folder.absPath)">
              <AppIcon name="folder" :size="13" />
            </AppButton>
            <AppButton
              v-if="folder.cleanable"
              size="xs"
              variant="danger"
              :disabled="busyKey === folder.key || folder.bytes === 0"
              @click="handleClean(folder.key, folderLabel(folder))"
            >
              {{ busyKey === folder.key ? t("storage.cleaning") : t("storage.clean") }}
            </AppButton>
          </div>
        </div>
        <div class="h-2 rounded-full bg-[var(--bg-elevated)] overflow-hidden">
          <div
            class="h-full rounded-full bg-[var(--accent)] transition-all"
            :style="{ width: `${folder.bytes > 0 ? ratioPercent(folder.bytes) : 0}%` }"
          />
        </div>
      </div>
    </div>
  </div>
</template>
