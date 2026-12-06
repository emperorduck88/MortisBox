<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { api, fallbackToOriginalImage, safeListen, toMediaUrl } from "@/api/tauri";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import { formatBytes, formatDuration, formatRelativeTime } from "@/utils/format";
import type { MediaRecord } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppModal from "@/components/ui/AppModal.vue";
import type { PreviewMediaPayload } from "@/components/ui/MediaLightbox.vue";

const emit = defineEmits<{
  preview: [media: PreviewMediaPayload];
}>();

const toast = useToastStore();
const { t } = useI18n();
const records = ref<MediaRecord[]>([]);
const kindFilter = ref<"all" | "screenshot" | "recording" | "audio">("all");
const searchQuery = ref("");
const transcribingId = ref<string | null>(null);
const ocrResultText = ref("");

const kindTabs = computed(() => [
  { k: "all", l: t("media.tabAll") },
  { k: "screenshot", l: t("media.tabScreenshot") },
  { k: "recording", l: t("media.tabRecording") },
  { k: "audio", l: t("media.tabAudio") },
]);

async function refresh() {
  try {
    records.value = await api.listMediaRecords(kindFilter.value, searchQuery.value);
  } catch {
    records.value = [];
  }
}

watch([kindFilter, searchQuery], () => {
  void refresh();
});

let unlistenMedia: (() => void) | null = null;

function onWindowFocus() {
  void refresh();
}

onMounted(async () => {
  await refresh();
  window.addEventListener("focus", onWindowFocus);
  unlistenMedia = await safeListen("media-updated", () => {
    void refresh();
  });
});

onBeforeUnmount(() => {
  window.removeEventListener("focus", onWindowFocus);
  unlistenMedia?.();
});

function openPreview(item: MediaRecord) {
  const kind =
    item.kind === "screenshot"
      ? "image"
      : item.kind === "recording"
      ? "video"
      : "audio";
  emit("preview", {
    kind,
    relPath: item.relPath,
    title: item.title || item.relPath,
  });
}

async function handleOcr(item: MediaRecord) {
  try {
    const res = await api.runNativeOcrOnFile(item.relPath);
    if (res.text) {
      ocrResultText.value = res.text;
      toast.success(t("main.ocrDone", { engine: res.engine }));
    } else {
      toast.warning(t("media.ocrEmpty"));
    }
  } catch (err) {
    toast.error(t("media.ocrFailed", { err: String(err) }));
  }
}

async function copyOcrResult() {
  if (!ocrResultText.value) return;
  await navigator.clipboard?.writeText(ocrResultText.value);
  toast.success(t("main.ocrCopied"));
}

async function handlePin(item: MediaRecord) {
  try {
    await api.openPinFromFile(item.relPath, item.width, item.height);
  } catch (err) {
    toast.error(t("main.pinFailed", { err: String(err) }));
  }
}

async function handleTranscribe(item: MediaRecord) {
  transcribingId.value = item.id;
  try {
    const updated = await api.transcribeMediaRecord(item.id);
    const idx = records.value.findIndex((r) => r.id === updated.id);
    if (idx !== -1) records.value[idx] = updated;
    toast.success(t("media.transcribeDone"));
  } catch (err) {
    toast.error(`${err}`);
  } finally {
    transcribingId.value = null;
  }
}

async function handleTranscriptToNote(item: MediaRecord) {
  try {
    await api.transcriptToNote(item.id);
    toast.success(t("media.savedTranscript"));
  } catch (err) {
    toast.error(t("media.toNoteFailed", { err: String(err) }));
  }
}

async function handleDelete(item: MediaRecord) {
  try {
    await api.deleteMediaRecord(item.id);
    records.value = records.value.filter((r) => r.id !== item.id);
    toast.info(t("media.deleted"));
  } catch (err) {
    toast.error(t("media.deleteFailed", { err: String(err) }));
  }
}

async function handleImportLocalMedia() {
  try {
    const picked = await openFileDialog({
      multiple: false,
      filters: [
        {
          name: t("media.importLocal"),
          extensions: [
            "mp4", "mov", "mkv", "webm", "avi", "m4v",
            "mp3", "m4a", "wav", "ogg", "flac", "aac",
          ],
        },
      ],
    });
    if (!picked || Array.isArray(picked)) return;
    await api.importLocalMediaForEditor(picked);
  } catch (err) {
    toast.error(t("media.importFailed", { err: String(err) }));
  }
}

async function handleOpenInEditor(item: MediaRecord) {
  try {
    await api.openMediaEditor({
      sessionId: `lib-${item.id.slice(0, 8)}-${Date.now()}`,
      mode: item.kind === "recording" ? "screen" : "audio",
      tempRelPath: item.relPath,
      byteSize: item.byteSize,
      durationMs: item.durationMs,
      width: item.width,
      height: item.height,
      fps: item.fps || 60,
      hasAudio: true,
    });
  } catch (err) {
    toast.error(t("media.importFailed", { err: String(err) }));
  }
}
</script>

<template>
  <div class="h-full flex flex-col gap-4 min-h-0">
    <div class="flex items-center justify-between">
      <div class="flex items-baseline gap-2.5">
        <h1 class="text-[20px] font-bold tracking-tight text-[var(--text-primary)]">
          {{ t("media.title") }}
        </h1>
        <span class="text-[12.5px] font-mono text-[var(--text-muted)]">
          {{ t("media.itemsCount", { n: records.length }) }}
        </span>
      </div>
      <AppButton size="xs" variant="primary" @click="handleImportLocalMedia">
        <AppIcon name="upload" :size="13" /> {{ t("media.importLocal") }}
      </AppButton>
    </div>

    <div class="flex flex-wrap items-center gap-2.5">
      <div
        class="flex-1 min-w-[200px] flex items-center gap-2 px-3 h-9 rounded-[10px] bg-[var(--bg-surface)] border border-[var(--border-subtle)] focus-within:border-[var(--accent)] transition-colors"
      >
        <AppIcon name="search" :size="15" class="text-[var(--text-muted)]" />
        <input
          v-model="searchQuery"
          type="text"
          :placeholder="t('media.searchPlaceholder')"
          class="flex-1 bg-transparent outline-none text-[13.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)]"
        />
      </div>

      <div class="flex rounded-[10px] bg-[var(--bg-surface)] border border-[var(--border-subtle)] p-1 gap-0.5">
        <button
          v-for="tab in kindTabs"
          :key="tab.k"
          type="button"
          class="px-3 py-1 text-[12.5px] font-medium rounded-[7px] cursor-pointer transition-colors"
          :class="
            kindFilter === tab.k
              ? 'bg-[var(--accent)] text-white'
              : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
          "
          @click="kindFilter = tab.k as typeof kindFilter"
        >
          {{ tab.l }}
        </button>
      </div>
    </div>

    <div class="flex-1 overflow-y-auto grid grid-cols-2 gap-3.5 content-start pr-1">
      <div
        v-if="records.length === 0"
        class="col-span-2 h-52 flex flex-col items-center justify-center text-[var(--text-muted)] gap-2.5"
      >
        <AppIcon name="media" :size="34" class="opacity-45" />
        <span class="text-[14px]">{{ t("media.empty") }}</span>
      </div>

      <div
        v-for="item in records"
        :key="item.id"
        class="panel-card p-3 flex flex-col gap-2.5 hover:border-[var(--border-strong)] transition-colors"
      >
        <!-- Thumbnail / cover -->
        <div
          class="relative h-32 rounded-lg overflow-hidden bg-black/40 flex items-center justify-center cursor-pointer"
          @click="openPreview(item)"
        >
          <img
            v-if="item.kind === 'screenshot'"
            :src="toMediaUrl(item.thumbRelPath || item.relPath)"
            class="w-full h-full object-cover"
            @error="fallbackToOriginalImage($event, item.relPath)"
          />
          <template v-else-if="item.kind === 'recording'">
            <img
              v-if="item.thumbRelPath"
              :src="toMediaUrl(item.thumbRelPath)"
              class="absolute inset-0 w-full h-full object-cover opacity-75"
              @error="fallbackToOriginalImage($event)"
            />
            <div class="relative z-10 w-10 h-10 rounded-full bg-black/65 text-white flex items-center justify-center">
              <AppIcon name="play" :size="17" />
            </div>
            <span class="absolute bottom-2 right-2 px-2 py-0.5 rounded-md bg-black/75 text-white text-[11.5px] font-mono">
              {{ formatDuration(item.durationMs) }} · {{ item.fps }}fps
            </span>
          </template>
          <div v-else class="flex flex-col items-center gap-2 text-[var(--accent)]">
            <AppIcon name="mic" :size="26" />
            <span class="text-[12.5px] font-mono text-[var(--text-secondary)]">
              {{ formatDuration(item.durationMs) }}
            </span>
          </div>
        </div>

        <div class="space-y-0.5">
          <div class="text-[14px] font-semibold truncate text-[var(--text-primary)]">{{ item.title }}</div>
          <div class="flex items-center justify-between text-[12px] text-[var(--text-muted)]">
            <span>
              {{ formatBytes(item.byteSize) }}
              <template v-if="item.width > 0"> · {{ item.width }}×{{ item.height }}</template>
            </span>
            <span>{{ formatRelativeTime(item.createdAt) }}</span>
          </div>
        </div>

        <div
          v-if="item.transcriptText"
          class="p-2.5 rounded-lg bg-[var(--bg-elevated)] text-[12.5px] text-[var(--text-secondary)] line-clamp-2 selectable"
        >
          {{ item.transcriptText }}
        </div>

        <div class="flex flex-wrap items-center gap-1.5 pt-0.5">
          <AppButton size="xs" @click="openPreview(item)">{{ t("common.preview") }}</AppButton>
          <template v-if="item.kind === 'screenshot'">
            <AppButton size="xs" variant="ghost" @click="handlePin(item)">{{ t("media.pin") }}</AppButton>
            <AppButton size="xs" variant="ghost" @click="handleOcr(item)">{{ t("media.ocr") }}</AppButton>
          </template>
          <template v-if="item.kind === 'audio' || item.kind === 'recording'">
            <AppButton size="xs" variant="ghost" @click="handleOpenInEditor(item)">
              <AppIcon name="scissors" :size="13" /> {{ t("media.editInEditor") }}
            </AppButton>
            <AppButton
              size="xs"
              variant="ghost"
              :disabled="transcribingId === item.id"
              @click="handleTranscribe(item)"
            >
              <AppIcon name="sparkle" :size="13" />
              {{ transcribingId === item.id ? t("media.transcribing") : t("media.transcribe") }}
            </AppButton>
            <AppButton
              v-if="item.transcriptText"
              size="xs"
              variant="ghost"
              @click="handleTranscriptToNote(item)"
            >
              {{ t("media.toNote") }}
            </AppButton>
          </template>
          <AppButton
            size="xs"
            variant="ghost"
            class="ml-auto"
            @click="handleDelete(item)"
          >
            <AppIcon name="trash" :size="13" />
          </AppButton>
        </div>
      </div>
    </div>

    <AppModal
      :open="Boolean(ocrResultText)"
      :title="t('main.ocrModalTitle')"
      @close="ocrResultText = ''"
    >
      <textarea
        v-model="ocrResultText"
        rows="8"
        class="w-full p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[14px] leading-relaxed selectable outline-none"
      />
      <template #footer>
        <AppButton size="sm" variant="primary" @click="copyOcrResult">
          {{ t("main.copyText") }}
        </AppButton>
      </template>
    </AppModal>
  </div>
</template>
