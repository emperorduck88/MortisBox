<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { save as saveFileDialog } from "@tauri-apps/plugin-dialog";
import { api, toMediaUrl } from "@/api/tauri";
import { useToastStore } from "@/stores/toast";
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
  scanQr: [relPath: string];
  pin: [relPath: string];
  openExternal: [relPath: string];
}>();

const { t } = useI18n();
const toast = useToastStore();
const zoom = ref(1);
const imgRef = ref<HTMLImageElement | null>(null);
const videoRef = ref<HTMLVideoElement | null>(null);
const audioRef = ref<HTMLAudioElement | null>(null);
const ctxMenu = ref<{ x: number; y: number } | null>(null);
const ctxMenuRef = ref<HTMLElement | null>(null);

const isDataUrl = computed(
  () => Boolean(props.media?.relPath?.startsWith("data:"))
);

watch(
  () => props.media,
  () => {
    zoom.value = 1;
    closeContextMenu();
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
  closeContextMenu();
  releaseMediaMemory();
  emit("close");
}

function handleBackdropMouseDown(ev: MouseEvent) {
  if (ev.button !== 0) return;
  if (ctxMenu.value) {
    closeContextMenu();
    return;
  }
  handleClose();
}

function onWheelImage(e: WheelEvent) {
  e.preventDefault();
  const delta = e.deltaY < 0 ? 0.15 : -0.15;
  zoom.value = Math.min(4, Math.max(0.3, Number((zoom.value + delta).toFixed(2))));
}

function resetZoom() {
  zoom.value = 1;
}

function openContextMenu(ev: MouseEvent) {
  if (!props.media || props.media.kind !== "image") return;
  ev.preventDefault();
  ev.stopPropagation();
  const estW = 180;
  const estH = 260;
  const pad = 10;
  const clickX = ev.clientX;
  const clickY = ev.clientY;
  const initX =
    clickX + estW > window.innerWidth - pad
      ? Math.max(pad, window.innerWidth - estW - pad)
      : clickX;
  const initY =
    clickY + estH > window.innerHeight - pad
      ? Math.max(pad, clickY - estH)
      : clickY;
  ctxMenu.value = { x: initX, y: initY };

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
    ctxMenu.value = { x, y };
  });
}

function closeContextMenu() {
  ctxMenu.value = null;
}

function handleCtxEmit(event: "pin" | "ocr" | "scanQr" | "openExternal") {
  const relPath = props.media?.relPath;
  closeContextMenu();
  if (!relPath) return;
  if (event === "pin") emit("pin", relPath);
  else if (event === "ocr") emit("ocr", relPath);
  else if (event === "scanQr") emit("scanQr", relPath);
  else emit("openExternal", relPath);
}

function renderImagePngBase64(): string | null {
  const img = imgRef.value;
  if (!img || !img.naturalWidth || !img.naturalHeight) return null;
  const canvas = document.createElement("canvas");
  canvas.width = img.naturalWidth;
  canvas.height = img.naturalHeight;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.drawImage(img, 0, 0, img.naturalWidth, img.naturalHeight);
  return canvas.toDataURL("image/png").replace(/^data:image\/png;base64,/, "");
}

async function copyImage() {
  closeContextMenu();
  const b64 = renderImagePngBase64();
  if (!b64) return;
  try {
    await api.copyImageBase64ToClipboard(b64);
    toast.success(t("pin.copiedToast"));
  } catch (err) {
    toast.error(t("pin.opFailed", { err: String(err) }));
  }
}

async function saveImageAs() {
  closeContextMenu();
  const b64 = renderImagePngBase64();
  if (!b64) return;
  try {
    const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
    const dest = await saveFileDialog({
      defaultPath: `mortisbox-image-${stamp}.png`,
      filters: [
        { name: "PNG Image", extensions: ["png"] },
        { name: "JPEG Image", extensions: ["jpg", "jpeg"] },
        { name: "WebP Image", extensions: ["webp"] },
      ],
    });
    if (!dest) return;
    await api.saveImageBase64ToPath(b64, dest);
    toast.success(t("pin.savedToast"));
  } catch (err) {
    toast.error(t("pin.opFailed", { err: String(err) }));
  }
}

function onWindowKeyDown(ev: KeyboardEvent) {
  if (ev.key === "Escape" && ctxMenu.value) {
    ev.preventDefault();
    ev.stopPropagation();
    closeContextMenu();
  }
}

onMounted(() => {
  window.addEventListener("pointerdown", closeContextMenu);
  window.addEventListener("keydown", onWindowKeyDown, true);
  window.addEventListener("resize", closeContextMenu);
});

onBeforeUnmount(() => {
  window.removeEventListener("pointerdown", closeContextMenu);
  window.removeEventListener("keydown", onWindowKeyDown, true);
  window.removeEventListener("resize", closeContextMenu);
  releaseMediaMemory();
});
</script>

<template>
  <Teleport to="body">
    <div
      v-if="media"
      class="fixed inset-0 z-[70] flex flex-col bg-black/85 backdrop-blur-sm"
      @mousedown.self="handleBackdropMouseDown"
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
          <AppButton v-if="!isDataUrl" size="xs" @click="emit('openExternal', media.relPath)">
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
        @mousedown.self="handleBackdropMouseDown"
        @contextmenu="media.kind === 'image' ? openContextMenu($event) : undefined"
      >
        <img
          v-if="media.kind === 'image'"
          ref="imgRef"
          :src="toMediaUrl(media.relPath)"
          :crossorigin="isDataUrl ? undefined : 'anonymous'"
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

    <!-- Image Preview Context Menu -->
    <div
      v-if="ctxMenu && media && media.kind === 'image'"
      ref="ctxMenuRef"
      class="fixed z-[75] w-max min-w-[160px] max-w-[calc(100vw-20px)] max-h-[85vh] overflow-y-auto py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px] text-[var(--text-primary)]"
      style="box-shadow: var(--shadow-popover)"
      :style="{ left: `${ctxMenu.x}px`, top: `${ctxMenu.y}px` }"
      @pointerdown.stop
      @mousedown.stop
      @click.stop
      @contextmenu.prevent
    >
      <button
        type="button"
        class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
        @click="copyImage"
      >
        <AppIcon name="copy" :size="13" />
        <span>{{ t("pin.copyImage") }}</span>
      </button>
      <button
        type="button"
        class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
        @click="saveImageAs"
      >
        <AppIcon name="download" :size="13" />
        <span>{{ t("pin.saveAs") }}</span>
      </button>
      <div class="my-1 border-t border-[var(--border-subtle)]" />
      <button
        type="button"
        class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
        @click="handleCtxEmit('pin')"
      >
        <AppIcon name="pin" :size="13" />
        <span>{{ t("lightbox.pin") }}</span>
      </button>
      <button
        type="button"
        class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
        @click="handleCtxEmit('ocr')"
      >
        <AppIcon name="ocr" :size="13" />
        <span>{{ t("lightbox.ocr") }}</span>
      </button>
      <button
        type="button"
        class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
        @click="handleCtxEmit('scanQr')"
      >
        <AppIcon name="qrcode" :size="13" />
        <span>{{ t("pin.qrTitle") }}</span>
      </button>
      <button
        v-if="!isDataUrl"
        type="button"
        class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
        @click="handleCtxEmit('openExternal')"
      >
        <AppIcon name="folder" :size="13" />
        <span>{{ t("lightbox.reveal") }}</span>
      </button>
      <button
        v-if="zoom !== 1"
        type="button"
        class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
        @click="
          closeContextMenu();
          resetZoom();
        "
      >
        <AppIcon name="undo" :size="13" />
        <span>{{ t("lightbox.resetZoom") }}</span>
      </button>
      <div class="my-1 border-t border-[var(--border-subtle)]" />
      <button
        type="button"
        class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
        @click="handleClose"
      >
        <AppIcon name="close" :size="13" />
        <span>{{ t("common.close") }}</span>
      </button>
    </div>
  </Teleport>
</template>
