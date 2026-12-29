<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { save as saveFileDialog } from "@tauri-apps/plugin-dialog";
import { api, toMediaUrl } from "@/api/tauri";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import type { ImageEditRequest, ImageEditSource, MediaFolder, RecordingDraft } from "@/types/models";
import AppButton from "./AppButton.vue";
import AppIcon from "./AppIcon.vue";

export interface PreviewMediaPayload {
  kind: "image" | "audio" | "video";
  relPath: string;
  title?: string;
  mediaId?: string;
  editSource?: ImageEditSource;
  videoDraft?: RecordingDraft;
  inMediaLibrary?: boolean;
  readonly?: boolean;
}

const props = defineProps<{
  media: PreviewMediaPayload | null;
}>();

const emit = defineEmits<{
  close: [];
  ocr: [relPath: string];
  scanQr: [relPath: string];
  pin: [relPath: string];
  edit: [req: ImageEditRequest];
  editVideo: [draft: RecordingDraft];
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
const ctxSaveRowRef = ref<HTMLElement | null>(null);
const mediaFolders = ref<MediaFolder[]>([]);
const savingToLibrary = ref(false);
const savedInSession = ref(false);
const currentSourceKey = ref<string | null>(null);
const localTitle = ref<string | null>(null);
const editingTitle = ref(false);
const editingTitleInput = ref("");
const titleInputRef = ref<HTMLInputElement | null>(null);
const toolbarSaveHover = ref(false);
const ctxSaveSubmenuPos = ref<{ x: number; y: number; side: "right" | "left" } | null>(null);
let toolbarSaveTimer: number | null = null;
let ctxSaveTimer: number | null = null;
let sourceCheckSeq = 0;

const libraryMediaId = computed(() =>
  props.media?.editSource?.kind === "media"
    ? props.media.editSource.id
    : props.media?.mediaId ?? null
);

const displayTitle = computed(
  () => localTitle.value ?? (props.media?.title || props.media?.relPath || "")
);

function startEditTitle() {
  if (!props.media || props.media.readonly) return;
  editingTitle.value = true;
  editingTitleInput.value = displayTitle.value;
  void nextTick(() => {
    titleInputRef.value?.focus();
    titleInputRef.value?.select();
  });
}

function cancelEditTitle() {
  editingTitle.value = false;
  editingTitleInput.value = "";
}

async function commitEditTitle() {
  if (!editingTitle.value) return;
  const nextTitle = editingTitleInput.value.trim();
  const prevTitle = displayTitle.value;
  editingTitle.value = false;
  editingTitleInput.value = "";
  if (!nextTitle || nextTitle === prevTitle) return;
  const id = libraryMediaId.value;
  if (id) {
    try {
      const updated = await api.renameMediaRecord(id, nextTitle);
      localTitle.value = updated.title;
    } catch (err) {
      toast.error(String(err));
    }
  } else {
    localTitle.value = nextTitle;
  }
}

async function computeSourceKey(media: PreviewMediaPayload): Promise<string | null> {
  const rel = media.relPath;
  if (!rel) return null;
  if (!rel.startsWith("data:")) {
    return `rel:${rel}`;
  }
  try {
    if (typeof crypto !== "undefined" && crypto.subtle) {
      const encoded = new TextEncoder().encode(rel);
      const digest = await crypto.subtle.digest("SHA-256", encoded);
      const hex = Array.from(new Uint8Array(digest))
        .map((b) => b.toString(16).padStart(2, "0"))
        .join("");
      return `data:${hex}`;
    }
  } catch {
    // ignore WebCrypto fallback failure
  }
  return null;
}

const isDataUrl = computed(
  () => Boolean(props.media?.relPath?.startsWith("data:"))
);

const isAlreadyInLibrary = computed(
  () =>
    props.media?.editSource?.kind === "media" ||
    Boolean(props.media?.inMediaLibrary) ||
    savedInSession.value
);

const saveFolderOptions = computed<
  Array<{ id: string | null; label: string; icon: string; dividerBefore?: boolean }>
>(() => [
  { id: null, label: t("lightbox.defaultFolder"), icon: "folder" },
  ...mediaFolders.value.map((f, idx) => ({
    id: f.id,
    label: f.name,
    icon: f.isPinned ? "arrow-to-top" : "folder",
    dividerBefore: idx === 0,
  })),
]);

async function loadMediaFolders() {
  try {
    mediaFolders.value = await api.listMediaFolders();
  } catch {
    mediaFolders.value = [];
  }
}

function clearSaveHoverTimers() {
  if (toolbarSaveTimer !== null) {
    window.clearTimeout(toolbarSaveTimer);
    toolbarSaveTimer = null;
  }
  if (ctxSaveTimer !== null) {
    window.clearTimeout(ctxSaveTimer);
    ctxSaveTimer = null;
  }
}

function onToolbarSaveEnter() {
  if (isAlreadyInLibrary.value) return;
  if (toolbarSaveTimer !== null) {
    window.clearTimeout(toolbarSaveTimer);
    toolbarSaveTimer = null;
  }
  toolbarSaveHover.value = true;
}

function onToolbarSaveLeave() {
  if (toolbarSaveTimer !== null) window.clearTimeout(toolbarSaveTimer);
  toolbarSaveTimer = window.setTimeout(() => {
    toolbarSaveHover.value = false;
    toolbarSaveTimer = null;
  }, 120);
}

function onCtxSaveEnter() {
  if (isAlreadyInLibrary.value) return;
  if (ctxSaveTimer !== null) {
    window.clearTimeout(ctxSaveTimer);
    ctxSaveTimer = null;
  }
  const el = ctxSaveRowRef.value;
  if (!el) return;
  const rect = el.getBoundingClientRect();
  const submenuW = 200; // 196px panel + 4px hover bridge
  const pad = 10;
  const openLeft = rect.right + submenuW > window.innerWidth - pad;
  const x = openLeft ? Math.max(pad, rect.left - submenuW) : rect.right;
  const maxY = Math.max(pad, window.innerHeight - 240);
  const y = Math.min(Math.max(pad, rect.top - 4), maxY);
  ctxSaveSubmenuPos.value = { x, y, side: openLeft ? "left" : "right" };
}

function onCtxSaveLeave() {
  if (ctxSaveTimer !== null) window.clearTimeout(ctxSaveTimer);
  ctxSaveTimer = window.setTimeout(() => {
    ctxSaveSubmenuPos.value = null;
    ctxSaveTimer = null;
  }, 120);
}

function cancelCtxSaveLeave() {
  if (ctxSaveTimer !== null) {
    window.clearTimeout(ctxSaveTimer);
    ctxSaveTimer = null;
  }
}

watch(
  () => props.media,
  async (next) => {
    const seq = ++sourceCheckSeq;
    zoom.value = 1;
    savedInSession.value = false;
    currentSourceKey.value = null;
    localTitle.value = null;
    editingTitle.value = false;
    editingTitleInput.value = "";
    toolbarSaveHover.value = false;
    clearSaveHoverTimers();
    closeContextMenu();
    if (!next || next.kind !== "image") return;
    if (next.editSource?.kind === "media" || next.inMediaLibrary) return;

    const key = await computeSourceKey(next);
    if (seq !== sourceCheckSeq) return;
    currentSourceKey.value = key;
    if (key) {
      try {
        const exists = await api.hasMediaSourceSaved(key);
        if (seq !== sourceCheckSeq) return;
        if (exists) {
          savedInSession.value = true;
          return;
        }
      } catch {
        // ignore check failure and allow saving
      }
    }
    void loadMediaFolders();
  },
  { immediate: true }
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
  if (!props.media || (props.media.kind !== "image" && props.media.kind !== "video")) return;
  ev.preventDefault();
  ev.stopPropagation();
  const estW = 180;
  const estH = props.media.kind === "image" ? 260 : 170;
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
  ctxSaveSubmenuPos.value = null;
  if (ctxSaveTimer !== null) {
    window.clearTimeout(ctxSaveTimer);
    ctxSaveTimer = null;
  }
}

function handleEditImage() {
  const m = props.media;
  if (!m || m.kind !== "image" || m.readonly) return;
  closeContextMenu();
  const req: ImageEditRequest = {
    relPath: m.relPath,
    title: displayTitle.value || m.title,
    source: m.editSource,
  };
  releaseMediaMemory();
  emit("close");
  emit("edit", req);
}

function handleEditVideo() {
  const m = props.media;
  if (!m || m.kind !== "video" || m.readonly || !m.videoDraft) return;
  closeContextMenu();
  const draft: RecordingDraft = {
    ...m.videoDraft,
    title: displayTitle.value || m.videoDraft.title,
  };
  releaseMediaMemory();
  emit("close");
  emit("editVideo", draft);
}

async function saveVideoAs() {
  const m = props.media;
  if (!m || m.kind !== "video" || isDataUrl.value) return;
  try {
    const ext = m.relPath.match(/\.([a-zA-Z0-9]+)$/)?.[1]?.toLowerCase() || "mp4";
    const base = (m.title || `mortisbox-video-${new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19)}`)
      .replace(/[\\/:*?"<>|]/g, "_")
      .replace(new RegExp(`\\.${ext}$`, "i"), "");
    const dest = await saveFileDialog({
      defaultPath: `${base}.${ext}`,
      filters: [
        { name: "Video", extensions: [ext, "mp4", "mov", "mkv", "webm", "avi", "gif"] },
      ],
    });
    if (!dest) return;
    await api.saveMediaFileToPath(m.relPath, dest);
    toast.success(t("lightbox.savedToast"));
  } catch (err) {
    toast.error(t("pin.opFailed", { err: String(err) }));
  }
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

async function saveToLibrary(folderId: string | null = null) {
  toolbarSaveHover.value = false;
  clearSaveHoverTimers();
  closeContextMenu();
  if (isAlreadyInLibrary.value) {
    return;
  }
  if (!props.media || props.media.kind !== "image" || savingToLibrary.value) return;
  const rel = props.media.relPath;
  const isLocalFile =
    Boolean(rel) &&
    !rel.startsWith("data:") &&
    !rel.startsWith("blob:") &&
    !rel.startsWith("http://") &&
    !rel.startsWith("https://");
  savingToLibrary.value = true;
  try {
    if (isLocalFile) {
      await api.saveImageFileToLibrary(
        rel,
        folderId,
        currentSourceKey.value,
        localTitle.value
      );
    } else {
      const img = imgRef.value;
      const b64 = renderImagePngBase64();
      if (!img || !b64) return;
      await api.saveImageToLibrary(
        b64,
        img.naturalWidth,
        img.naturalHeight,
        false,
        folderId,
        currentSourceKey.value,
        localTitle.value
      );
    }
    savedInSession.value = true;
    if (folderId) {
      const folderName = mediaFolders.value.find((f) => f.id === folderId)?.name;
      toast.success(
        folderName
          ? t("lightbox.savedToLibraryFolder", { name: folderName })
          : t("lightbox.savedToLibrary")
      );
    } else {
      toast.success(t("lightbox.savedToLibrary"));
    }
  } catch (err) {
    toast.error(t("pin.opFailed", { err: String(err) }));
  } finally {
    savingToLibrary.value = false;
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

function onWindowKeyDownCapture(ev: KeyboardEvent) {
  if (ev.key === "Escape" && ctxMenu.value) {
    ev.preventDefault();
    ev.stopPropagation();
    closeContextMenu();
  }
}

function onWindowKeyDownBubble(ev: KeyboardEvent) {
  if (ev.key !== "Escape" || ev.defaultPrevented) return;
  if (!props.media || editingTitle.value || ctxMenu.value) return;
  if (document.querySelector('[data-app-modal="true"]')) return;
  ev.preventDefault();
  handleClose();
}

onMounted(() => {
  window.addEventListener("pointerdown", closeContextMenu);
  window.addEventListener("keydown", onWindowKeyDownCapture, true);
  window.addEventListener("keydown", onWindowKeyDownBubble);
  window.addEventListener("resize", closeContextMenu);
});

onBeforeUnmount(() => {
  clearSaveHoverTimers();
  window.removeEventListener("pointerdown", closeContextMenu);
  window.removeEventListener("keydown", onWindowKeyDownCapture, true);
  window.removeEventListener("keydown", onWindowKeyDownBubble);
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
        <div class="min-w-0 max-w-[55%] flex items-center">
          <input
            v-if="editingTitle"
            ref="titleInputRef"
            v-model="editingTitleInput"
            type="text"
            class="w-[260px] max-w-full h-6 px-2 rounded bg-white/12 border border-[var(--accent)] outline-none text-xs font-medium text-white"
            @keydown.enter.stop.prevent="commitEditTitle"
            @keydown.esc.stop.prevent="cancelEditTitle"
            @blur="commitEditTitle"
          />
          <div
            v-else
            class="group/title flex items-center gap-1 min-w-0"
            :class="!media.readonly ? 'cursor-text' : ''"
            :title="!media.readonly ? t('media.dblClickRename') : displayTitle"
            @dblclick.stop="startEditTitle"
          >
            <span class="text-xs font-medium truncate min-w-0" :class="!media.readonly ? 'group-hover/title:text-white/90' : ''">
              {{ displayTitle }}
            </span>
            <button
              v-if="!media.readonly"
              type="button"
              class="opacity-0 group-hover/title:opacity-100 focus:opacity-100 transition-opacity shrink-0 p-0.5 rounded text-white/60 hover:text-white hover:bg-white/15 cursor-pointer"
              :title="t('media.renameTitle')"
              @click.stop="startEditTitle"
            >
              <AppIcon name="pencil" :size="12" />
            </button>
          </div>
        </div>
        <div class="flex items-center gap-1.5">
          <template v-if="media.kind === 'image'">
            <span class="text-[11px] text-white/65 mr-1">
              {{ Math.round(zoom * 100) }}%
            </span>
            <AppButton v-if="!media.readonly" size="xs" @click="handleEditImage">
              <AppIcon name="edit" :size="13" /> {{ t("lightbox.edit") }}
            </AppButton>
            <div
              class="relative"
              @mouseenter="onToolbarSaveEnter"
              @mouseleave="onToolbarSaveLeave"
            >
              <AppButton
                size="xs"
                :disabled="savingToLibrary || isAlreadyInLibrary"
                :title="isAlreadyInLibrary ? t('lightbox.alreadyInLibrary') : undefined"
                @click="saveToLibrary(null)"
              >
                <AppIcon name="media" :size="13" /> {{ t("lightbox.save") }}
              </AppButton>
              <div
                v-if="toolbarSaveHover && !isAlreadyInLibrary"
                class="absolute right-0 top-full pt-1 z-[76]"
                @mouseenter="onToolbarSaveEnter"
                @mouseleave="onToolbarSaveLeave"
              >
                <div
                  class="min-w-[180px] max-w-[240px] max-h-[220px] overflow-y-auto py-1 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px] text-[var(--text-primary)]"
                  style="box-shadow: var(--shadow-popover)"
                >
                  <template v-for="opt in saveFolderOptions" :key="opt.id ?? '__default__'">
                    <div v-if="opt.dividerBefore" class="my-1 border-t border-[var(--border-subtle)]" />
                    <button
                      type="button"
                      class="flex items-center gap-2 w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
                      @click.stop="saveToLibrary(opt.id)"
                    >
                      <AppIcon :name="opt.icon" :size="12" class="opacity-75 shrink-0" />
                      <span class="truncate">{{ opt.label }}</span>
                    </button>
                  </template>
                </div>
              </div>
            </div>
            <AppButton size="xs" @click="emit('pin', media.relPath)">
              <AppIcon name="pin" :size="13" /> {{ t("lightbox.pin") }}
            </AppButton>
            <AppButton size="xs" @click="emit('ocr', media.relPath)">
              <AppIcon name="ocr" :size="13" /> {{ t("lightbox.ocr") }}
            </AppButton>
          </template>
          <template v-else-if="media.kind === 'video'">
            <AppButton v-if="!media.readonly && media.videoDraft" size="xs" @click="handleEditVideo">
              <AppIcon name="scissors" :size="13" /> {{ t("lightbox.edit") }}
            </AppButton>
            <AppButton
              v-if="isAlreadyInLibrary"
              size="xs"
              disabled
              :title="t('lightbox.alreadyInLibrary')"
            >
              <AppIcon name="media" :size="13" /> {{ t("lightbox.save") }}
            </AppButton>
            <AppButton v-if="!isDataUrl" size="xs" @click="saveVideoAs">
              <AppIcon name="download" :size="13" /> {{ t("lightbox.saveAs") }}
            </AppButton>
          </template>
          <AppButton v-if="!isDataUrl" size="xs" @click="emit('openExternal', media.relPath)">
            <AppIcon name="folder-open" :size="13" /> {{ t("lightbox.reveal") }}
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
        @contextmenu="media.kind === 'image' || media.kind === 'video' ? openContextMenu($event) : undefined"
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

    <!-- Image / Video Preview Context Menu -->
    <div
      v-if="ctxMenu && media && (media.kind === 'image' || media.kind === 'video')"
      ref="ctxMenuRef"
      class="fixed z-[75] w-max min-w-[160px] max-w-[calc(100vw-20px)] max-h-[85vh] overflow-y-auto py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px] text-[var(--text-primary)]"
      style="box-shadow: var(--shadow-popover)"
      :style="{ left: `${ctxMenu.x}px`, top: `${ctxMenu.y}px` }"
      @pointerdown.stop
      @mousedown.stop
      @click.stop
      @contextmenu.prevent
    >
      <template v-if="media.kind === 'image'">
        <button
          v-if="!media.readonly"
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="handleEditImage"
        >
          <AppIcon name="edit" :size="13" />
          <span>{{ t("lightbox.edit") }}</span>
        </button>
        <button
          ref="ctxSaveRowRef"
          type="button"
          :disabled="savingToLibrary || isAlreadyInLibrary"
          :title="isAlreadyInLibrary ? t('lightbox.alreadyInLibrary') : undefined"
          class="flex items-center justify-between gap-3 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed disabled:hover:bg-transparent"
          @mouseenter="onCtxSaveEnter"
          @mouseleave="onCtxSaveLeave"
          @click="saveToLibrary(null)"
        >
          <span class="flex items-center gap-2">
            <AppIcon name="media" :size="13" />
            <span>{{ t("lightbox.save") }}</span>
          </span>
          <span v-if="!isAlreadyInLibrary" class="text-[11px] opacity-60">▸</span>
        </button>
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
          <AppIcon name="folder-open" :size="13" />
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
      </template>
      <template v-else-if="media.kind === 'video'">
        <button
          v-if="!media.readonly && media.videoDraft"
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="handleEditVideo"
        >
          <AppIcon name="scissors" :size="13" />
          <span>{{ t("lightbox.edit") }}</span>
        </button>
        <button
          v-if="isAlreadyInLibrary"
          type="button"
          disabled
          :title="t('lightbox.alreadyInLibrary')"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap opacity-45 cursor-not-allowed"
        >
          <AppIcon name="media" :size="13" />
          <span>{{ t("lightbox.save") }}</span>
        </button>
        <button
          v-if="!isDataUrl"
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="
            closeContextMenu();
            saveVideoAs();
          "
        >
          <AppIcon name="download" :size="13" />
          <span>{{ t("pin.saveAs") }}</span>
        </button>
        <div v-if="!isDataUrl" class="my-1 border-t border-[var(--border-subtle)]" />
        <button
          v-if="!isDataUrl"
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="handleCtxEmit('openExternal')"
        >
          <AppIcon name="folder-open" :size="13" />
          <span>{{ t("lightbox.reveal") }}</span>
        </button>
      </template>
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

    <!-- Image Preview Right-Click Save-to-Folder Submenu (fixed so ctxMenu overflow never clips it) -->
    <div
      v-if="ctxMenu && ctxSaveSubmenuPos && media && media.kind === 'image' && !isAlreadyInLibrary"
      class="fixed z-[76]"
      :class="ctxSaveSubmenuPos.side === 'right' ? 'pl-1' : 'pr-1'"
      :style="{ left: `${ctxSaveSubmenuPos.x}px`, top: `${ctxSaveSubmenuPos.y}px` }"
      @mouseenter="cancelCtxSaveLeave"
      @mouseleave="onCtxSaveLeave"
      @pointerdown.stop
      @mousedown.stop
      @click.stop
      @contextmenu.prevent
    >
      <div
        class="w-[196px] max-h-[220px] overflow-y-auto py-1 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px] text-[var(--text-primary)]"
        style="box-shadow: var(--shadow-popover)"
      >
        <template v-for="opt in saveFolderOptions" :key="opt.id ?? '__default__'">
          <div v-if="opt.dividerBefore" class="my-1 border-t border-[var(--border-subtle)]" />
          <button
            type="button"
            class="flex items-center gap-2 w-full px-3 py-1.5 text-left hover:bg-[var(--bg-hover)] cursor-pointer"
            @click="saveToLibrary(opt.id)"
          >
            <AppIcon :name="opt.icon" :size="12" class="opacity-75 shrink-0" />
            <span class="truncate">{{ opt.label }}</span>
          </button>
        </template>
      </div>
    </div>
  </Teleport>
</template>
