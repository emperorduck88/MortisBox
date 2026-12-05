<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from "vue";
import { toMediaUrl } from "@/api/tauri";
import { useI18n } from "@/i18n";
import AppButton from "./AppButton.vue";
import AppIcon from "./AppIcon.vue";

export interface PreviewMediaPayload {
  kind: "image" | "audio" | "video";
  relPath: string;
  title?: string;
}

const props = defineProps<{
  media: PreviewMediaPayload | null;
}>();

const emit = defineEmits<{
  close: [];
  ocr: [relPath: string];
  pin: [relPath: string];
  openExternal: [relPath: string];
}>();

const { t } = useI18n();
const zoom = ref(1);
const videoRef = ref<HTMLVideoElement | null>(null);
const audioRef = ref<HTMLAudioElement | null>(null);

watch(
  () => props.media,
  () => {
    zoom.value = 1;
  }
);

function releaseMediaMemory() {
  if (videoRef.value) {
    videoRef.value.pause();
    videoRef.value.removeAttribute("src");
    videoRef.value.load();
  }
  if (audioRef.value) {
    audioRef.value.pause();
    audioRef.value.removeAttribute("src");
    audioRef.value.load();
  }
}

function handleClose() {
  releaseMediaMemory();
  emit("close");
}

function onWheelImage(e: WheelEvent) {
  e.preventDefault();
  const delta = e.deltaY < 0 ? 0.15 : -0.15;
  zoom.value = Math.min(4, Math.max(0.3, Number((zoom.value + delta).toFixed(2))));
}

onBeforeUnmount(releaseMediaMemory);
</script>

<template>
  <Teleport to="body">
    <div
      v-if="media"
      class="fixed inset-0 z-[70] flex flex-col bg-black/85 backdrop-blur-sm"
      @mousedown.self="handleClose"
    >
      <div
        class="flex items-center justify-between px-4 py-2.5 border-b border-white/10 text-white"
      >
        <div class="text-xs font-medium truncate max-w-[55%]">
          {{ media.title || media.relPath }}
        </div>
        <div class="flex items-center gap-1.5">
          <template v-if="media.kind === 'image'">
            <span class="text-[11px] text-white/65 mr-1">
              {{ Math.round(zoom * 100) }}%
            </span>
            <AppButton size="xs" @click="emit('pin', media.relPath)">
              <AppIcon name="pin" :size="13" /> {{ t("lightbox.pin") }}
            </AppButton>
            <AppButton size="xs" @click="emit('ocr', media.relPath)">
              <AppIcon name="ocr" :size="13" /> {{ t("lightbox.ocr") }}
            </AppButton>
          </template>
          <AppButton size="xs" @click="emit('openExternal', media.relPath)">
            <AppIcon name="folder" :size="13" /> {{ t("lightbox.reveal") }}
          </AppButton>
          <button
            type="button"
            class="p-1.5 rounded-lg hover:bg-white/15 text-white cursor-pointer"
            @click="handleClose"
          >
            <AppIcon name="close" :size="16" />
          </button>
        </div>
      </div>

      <div
        class="flex-1 flex items-center justify-center overflow-hidden p-4"
        @mousedown.self="handleClose"
      >
        <img
          v-if="media.kind === 'image'"
          :src="toMediaUrl(media.relPath)"
          class="max-w-full max-h-full object-contain transition-transform duration-75"
          :style="{ transform: `scale(${zoom})` }"
          @wheel="onWheelImage"
        />

        <video
          v-else-if="media.kind === 'video'"
          ref="videoRef"
          :src="toMediaUrl(media.relPath)"
          controls
          autoplay
          preload="metadata"
          class="max-w-full max-h-full rounded-lg bg-black shadow-2xl"
        />

        <div
          v-else-if="media.kind === 'audio'"
          class="panel-card p-6 w-full max-w-md flex flex-col items-center gap-4"
        >
          <div
            class="w-12 h-12 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center"
          >
            <AppIcon name="volume" :size="24" />
          </div>
          <div class="text-xs text-[var(--text-secondary)] truncate max-w-full">
            {{ media.title || media.relPath }}
          </div>
          <audio
            ref="audioRef"
            :src="toMediaUrl(media.relPath)"
            controls
            autoplay
            class="w-full"
          />
        </div>
      </div>
    </div>
  </Teleport>
</template>
