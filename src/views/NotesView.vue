<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { api, fallbackToOriginalImage, isTauriEnv, toMediaUrl } from "@/api/tauri";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import { formatBytes, formatRelativeTime } from "@/utils/format";
import type { NoteAttachment, NoteItem } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import type { PreviewMediaPayload } from "@/components/ui/MediaLightbox.vue";

const emit = defineEmits<{
  preview: [media: PreviewMediaPayload];
  createReminderFromNote: [note: NoteItem];
}>();

const toast = useToastStore();
const { t } = useI18n();

const notes = ref<NoteItem[]>([]);
const selectedId = ref<string | null>(null);
const searchQuery = ref("");
const showTrash = ref(false);
const savingState = ref<"idle" | "saving" | "saved">("idle");
const tagInput = ref("");

const activeNote = computed(
  () => notes.value.find((n) => n.id === selectedId.value) ?? null
);

let saveTimer: number | null = null;
let pendingSnapshot: {
  id: string;
  title: string;
  content: string;
  tags: string[];
  isPinned: boolean;
} | null = null;

async function flushPendingAutoSave() {
  if (saveTimer) {
    window.clearTimeout(saveTimer);
    saveTimer = null;
  }
  if (!pendingSnapshot) return;
  const snap = pendingSnapshot;
  pendingSnapshot = null;
  try {
    const updated = await api.upsertNote(snap);
    const idx = notes.value.findIndex((n) => n.id === updated.id);
    if (idx !== -1) {
      // Only sync metadata timestamp so in-flight typing or newly added attachments are never overwritten
      notes.value[idx].updatedAt = updated.updatedAt;
    }
    savingState.value = "saved";
  } catch {
    savingState.value = "idle";
  }
}

async function refresh(keepSelection = true) {
  try {
    const list = await api.listNotes(searchQuery.value, "", showTrash.value);
    notes.value = list;
    if (!keepSelection || !list.some((n) => n.id === selectedId.value)) {
      selectedId.value = list[0]?.id ?? null;
    }
  } catch {
    notes.value = [];
  }
}

watch([searchQuery, showTrash], () => {
  void refresh(false);
});

let unlistenDragDrop: (() => void) | null = null;
const SUPPORTED_MEDIA_EXTS = new Set([
  "png", "jpg", "jpeg", "webp", "gif", "bmp",
  "mp4", "mov", "webm", "mkv", "avi",
  "mp3", "m4a", "wav", "ogg", "flac", "aac",
]);

onMounted(async () => {
  void refresh(false);
  if (isTauriEnv()) {
    try {
      // Native OS drag-drop copies files directly by disk path (0 bytes in JS RAM, never freezes WebView!)
      unlistenDragDrop = await getCurrentWindow().onDragDropEvent(async (ev) => {
        if (ev.payload.type !== "drop" || !activeNote.value || activeNote.value.isDeleted) {
          return;
        }
        let added = 0;
        for (const filePath of ev.payload.paths) {
          const ext = filePath.split(".").pop()?.toLowerCase() ?? "";
          if (!SUPPORTED_MEDIA_EXTS.has(ext)) continue;
          try {
            const att = await api.addNoteAttachmentFromPath(activeNote.value.id, filePath);
            activeNote.value.attachments.push(att);
            added++;
          } catch (err) {
            toast.error(t("notes.addMediaFailed", { err: String(err) }));
          }
        }
        if (added > 0) {
          toast.success(t("notes.archivedCount", { n: added }));
        }
      });
    } catch {
      // fallback to DOM drop
    }
  }
});

onBeforeUnmount(() => {
  unlistenDragDrop?.();
  void flushPendingAutoSave();
});

async function createNote() {
  await flushPendingAutoSave();
  try {
    const created = await api.upsertNote({
      title: "",
      content: "",
      tags: [],
      isPinned: false,
    });
    showTrash.value = false;
    notes.value.unshift(created);
    selectedId.value = created.id;
  } catch (err) {
    toast.error(t("notes.createFailed", { err: String(err) }));
  }
}

async function selectNote(id: string) {
  if (selectedId.value === id) return;
  await flushPendingAutoSave();
  selectedId.value = id;
}

function scheduleAutoSave() {
  if (!activeNote.value || activeNote.value.isDeleted) return;
  savingState.value = "saving";
  if (saveTimer) window.clearTimeout(saveTimer);
  pendingSnapshot = {
    id: activeNote.value.id,
    title: activeNote.value.title,
    content: activeNote.value.content,
    tags: [...activeNote.value.tags],
    isPinned: activeNote.value.isPinned,
  };
  saveTimer = window.setTimeout(() => {
    void flushPendingAutoSave();
  }, 450);
}

function addTag() {
  const val = tagInput.value.trim();
  if (!val || !activeNote.value) return;
  if (!activeNote.value.tags.includes(val)) {
    activeNote.value.tags.push(val);
    scheduleAutoSave();
  }
  tagInput.value = "";
}

function removeTag(tag: string) {
  if (!activeNote.value) return;
  activeNote.value.tags = activeNote.value.tags.filter((t) => t !== tag);
  scheduleAutoSave();
}

async function togglePin() {
  if (!activeNote.value) return;
  activeNote.value.isPinned = !activeNote.value.isPinned;
  scheduleAutoSave();
}

async function pickMediaFiles() {
  if (!activeNote.value) return;
  try {
    const selected = await openFileDialog({
      multiple: true,
      filters: [
        {
          name: t("notes.mediaFilter"),
          extensions: [
            "png",
            "jpg",
            "jpeg",
            "webp",
            "gif",
            "bmp",
            "mp4",
            "mov",
            "webm",
            "mkv",
            "mp3",
            "m4a",
            "wav",
            "ogg",
            "flac",
          ],
        },
      ],
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    for (const p of paths) {
      const att = await api.addNoteAttachmentFromPath(activeNote.value.id, p);
      activeNote.value.attachments.push(att);
    }
    toast.success(t("notes.archivedCount", { n: paths.length }));
  } catch (err) {
    toast.error(t("notes.addMediaFailed", { err: String(err) }));
  }
}

async function ingestFileList(files: File[]) {
  if (!activeNote.value || activeNote.value.isDeleted) return;
  const MAX_PASTE_BYTES = 40 * 1024 * 1024; // Cap base64 JS paste to 40MB to prevent WebView OOM/freeze
  for (const file of files) {
    if (
      !file.type.startsWith("image/") &&
      !file.type.startsWith("audio/") &&
      !file.type.startsWith("video/")
    ) {
      continue;
    }
    if (file.size > MAX_PASTE_BYTES) {
      toast.warning(t("notes.pasteTooLarge", { name: file.name || t("notes.fileFallback") }));
      continue;
    }
    try {
      const buffer = await file.arrayBuffer();
      const bytes = new Uint8Array(buffer);
      let binary = "";
      const chunk = 0x8000;
      for (let i = 0; i < bytes.length; i += chunk) {
        binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
      }
      const b64 = btoa(binary);
      const ext = file.type.split("/")[1] || "bin";
      const fileName = file.name || `pasted_${Date.now()}.${ext}`;
      const att = await api.addNoteAttachmentFromBytes(
        activeNote.value.id,
        fileName,
        file.type,
        b64
      );
      activeNote.value.attachments.push(att);
      toast.success(t("notes.savedAttachment", { name: fileName }));
    } catch (err) {
      toast.error(t("notes.saveMediaFailed", { err: String(err) }));
    }
  }
}

async function handlePaste(e: ClipboardEvent) {
  if (!activeNote.value || activeNote.value.isDeleted) return;
  const files = Array.from(e.clipboardData?.files ?? []);
  if (files.length === 0) return;
  e.preventDefault();
  await ingestFileList(files);
}

async function handleDrop(e: DragEvent) {
  // Inside Tauri desktop runtime, native onDragDropEvent handles local files directly via disk path without JS RAM spikes
  if (isTauriEnv()) return;
  if (!activeNote.value || activeNote.value.isDeleted) return;
  const files = Array.from(e.dataTransfer?.files ?? []);
  if (files.length === 0) return;
  await ingestFileList(files);
}

async function removeAttachment(att: NoteAttachment) {
  if (!activeNote.value) return;
  try {
    await api.deleteNoteAttachment(att.id);
    activeNote.value.attachments = activeNote.value.attachments.filter(
      (a) => a.id !== att.id
    );
    toast.info(t("notes.removedAttachment"));
  } catch (err) {
    toast.error(t("notes.removeAttachmentFailed", { err: String(err) }));
  }
}

async function moveToTrash() {
  if (!activeNote.value) return;
  await api.softDeleteNote(activeNote.value.id);
  toast.info(t("notes.movedToTrash"));
  await refresh(false);
}

async function restoreFromTrash() {
  if (!activeNote.value) return;
  await api.restoreNote(activeNote.value.id);
  toast.success(t("notes.restored"));
  await refresh(false);
}

async function deletePermanently() {
  if (!activeNote.value) return;
  await api.permanentDeleteNote(activeNote.value.id);
  toast.info(t("notes.deletedPermanent"));
  await refresh(false);
}

async function emptyTrash() {
  const freed = await api.emptyNoteTrash();
  toast.success(t("notes.trashEmptied", { size: formatBytes(freed) }));
  await refresh(false);
}
</script>

<template>
  <div class="h-full flex gap-4 min-h-0">
    <!-- Left note list -->
    <div class="w-64 shrink-0 flex flex-col gap-3 min-h-0">
      <div class="flex items-center justify-between">
        <h1 class="text-[20px] font-bold tracking-tight text-[var(--text-primary)]">
          {{ t("notes.title") }}
        </h1>
        <AppButton variant="primary" size="xs" :title="t('notes.newTitle')" @click="createNote">
          <AppIcon name="plus" :size="14" /> {{ t("notes.new") }}
        </AppButton>
      </div>

      <div
        class="flex items-center gap-2 px-3 h-9 rounded-[10px] bg-[var(--bg-surface)] border border-[var(--border-subtle)] focus-within:border-[var(--accent)] transition-colors"
      >
        <AppIcon name="search" :size="14" class="text-[var(--text-muted)]" />
        <input
          v-model="searchQuery"
          type="text"
          :placeholder="t('notes.searchPlaceholder')"
          class="w-full bg-transparent outline-none text-[13.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)]"
        />
      </div>

      <div class="flex items-center justify-between text-[12.5px] px-0.5">
        <div class="flex gap-1">
          <button
            type="button"
            class="px-2.5 py-1 rounded-lg cursor-pointer transition-colors"
            :class="
              !showTrash
                ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-semibold'
                : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
            "
            @click="showTrash = false"
          >
            {{ t("notes.allNotes") }}
          </button>
          <button
            type="button"
            class="px-2.5 py-1 rounded-lg cursor-pointer transition-colors"
            :class="
              showTrash
                ? 'bg-[var(--danger)]/15 text-[var(--danger)] font-semibold'
                : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
            "
            @click="showTrash = true"
          >
            {{ t("notes.trash") }}
          </button>
        </div>
        <button
          v-if="showTrash && notes.length > 0"
          type="button"
          class="text-[var(--danger)] hover:underline cursor-pointer"
          @click="emptyTrash"
        >
          {{ t("common.clear") }}
        </button>
      </div>

      <div class="flex-1 overflow-y-auto space-y-2 pr-0.5">
        <div
          v-for="note in notes"
          :key="note.id"
          class="p-3 rounded-xl border cursor-pointer transition-all"
          :class="
            selectedId === note.id
              ? 'bg-[var(--accent-soft)] border-[var(--accent)]/45'
              : 'bg-[var(--bg-surface)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]'
          "
          @click="selectNote(note.id)"
        >
          <div class="flex items-center justify-between gap-1.5">
            <span class="text-[14px] font-semibold truncate text-[var(--text-primary)]">
              {{ note.title || t("notes.untitled") }}
            </span>
            <AppIcon
              v-if="note.isPinned"
              name="pin"
              :size="12"
              class="text-[var(--accent)] shrink-0"
            />
          </div>
          <p class="text-[12.5px] text-[var(--text-secondary)] truncate mt-1">
            {{
              note.content ||
              (note.attachments.length
                ? t("notes.attachmentsBadge", { n: note.attachments.length })
                : t("notes.blankNote"))
            }}
          </p>
          <div class="flex items-center justify-between mt-2 text-[11.5px] text-[var(--text-muted)]">
            <span>{{ formatRelativeTime(note.updatedAt) }}</span>
            <span v-if="note.attachments.length > 0">
              📎 {{ note.attachments.length }}
            </span>
          </div>
        </div>
      </div>
    </div>

    <!-- Right auto-save rich media editor -->
    <div
      v-if="activeNote"
      class="flex-1 panel-card flex flex-col min-w-0 overflow-hidden"
      @paste="handlePaste"
      @dragover.prevent
      @drop.prevent="handleDrop"
    >
      <!-- Editor toolbar -->
      <div
        class="flex items-center justify-between px-4 py-2.5 border-b border-[var(--border-subtle)] gap-2"
      >
        <div class="text-[12.5px] text-[var(--text-muted)]">
          <span v-if="activeNote.isDeleted" class="text-[var(--danger)]">{{ t("notes.trashReadonly") }}</span>
          <span v-else-if="savingState === 'saving'">{{ t("notes.autoSaving") }}</span>
          <span v-else>{{ t("notes.autoSaved") }}</span>
        </div>
        <div class="flex items-center gap-1">
          <template v-if="!activeNote.isDeleted">
            <AppButton size="xs" @click="pickMediaFiles">
              <AppIcon name="media" :size="13" /> {{ t("notes.insertMedia") }}
            </AppButton>
            <AppButton
              size="xs"
              variant="ghost"
              :active="activeNote.isPinned"
              :title="t('common.pin')"
              @click="togglePin"
            >
              <AppIcon name="pin" :size="14" />
            </AppButton>
            <AppButton
              size="xs"
              variant="ghost"
              :title="t('notes.toReminderTitle')"
              @click="emit('createReminderFromNote', activeNote)"
            >
              <AppIcon name="bell" :size="14" />
            </AppButton>
            <AppButton size="xs" variant="ghost" :title="t('notes.moveToTrashTitle')" @click="moveToTrash">
              <AppIcon name="trash" :size="14" />
            </AppButton>
          </template>
          <template v-else>
            <AppButton size="xs" variant="primary" @click="restoreFromTrash">
              {{ t("notes.restore") }}
            </AppButton>
            <AppButton size="xs" variant="danger" @click="deletePermanently">
              {{ t("notes.deletePermanent") }}
            </AppButton>
          </template>
        </div>
      </div>

      <!-- Content area -->
      <div class="flex-1 overflow-y-auto p-5 space-y-3.5">
        <input
          v-model="activeNote.title"
          :readonly="activeNote.isDeleted"
          type="text"
          :placeholder="t('notes.titlePlaceholder')"
          class="w-full bg-transparent outline-none text-[20px] font-bold tracking-tight text-[var(--text-primary)] placeholder:text-[var(--text-muted)] selectable"
          @input="scheduleAutoSave"
        />

        <!-- Tags row -->
        <div class="flex flex-wrap items-center gap-1.5">
          <span
            v-for="tag in activeNote.tags"
            :key="tag"
            class="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full text-[12px] bg-[var(--bg-elevated)] text-[var(--text-secondary)]"
          >
            #{{ tag }}
            <button
              v-if="!activeNote.isDeleted"
              type="button"
              class="hover:text-[var(--danger)] cursor-pointer"
              @click="removeTag(tag)"
            >
              ×
            </button>
          </span>
          <input
            v-if="!activeNote.isDeleted"
            v-model="tagInput"
            type="text"
            :placeholder="t('notes.addTagPlaceholder')"
            class="w-32 bg-transparent outline-none text-[12.5px] text-[var(--text-secondary)] placeholder:text-[var(--text-muted)]"
            @keydown.enter.prevent="addTag"
          />
        </div>

        <textarea
          v-model="activeNote.content"
          :readonly="activeNote.isDeleted"
          rows="9"
          :placeholder="t('notes.contentPlaceholder')"
          class="w-full bg-transparent outline-none text-[14.5px] leading-[1.7] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] resize-y min-h-[180px] selectable"
          @input="scheduleAutoSave"
        />

        <!-- Media attachments gallery (lightweight preview) -->
        <div v-if="activeNote.attachments.length > 0" class="space-y-2.5 pt-3 border-t border-[var(--border-subtle)]">
          <div class="text-[12.5px] text-[var(--text-muted)] font-medium">
            {{ t("notes.attachmentsHeader", { n: activeNote.attachments.length }) }}
          </div>
          <div class="grid grid-cols-2 gap-3">
            <div
              v-for="att in activeNote.attachments"
              :key="att.id"
              class="elevated-card p-2.5 flex flex-col gap-2 relative group"
            >
              <!-- Image card -->
              <img
                v-if="att.kind === 'image'"
                :src="toMediaUrl(att.thumbRelPath || att.relPath)"
                class="w-full h-32 object-cover rounded-lg cursor-pointer bg-black/25"
                @error="fallbackToOriginalImage($event, att.relPath)"
                @click="
                  emit('preview', {
                    kind: 'image',
                    relPath: att.relPath,
                    title: att.fileName,
                  })
                "
              />

              <!-- Video lazy cover card -->
              <div
                v-else-if="att.kind === 'video'"
                class="relative w-full h-32 rounded-lg bg-black/60 flex flex-col items-center justify-center cursor-pointer overflow-hidden"
                @click="
                  emit('preview', {
                    kind: 'video',
                    relPath: att.relPath,
                    title: att.fileName,
                  })
                "
              >
                <img
                  v-if="att.thumbRelPath"
                  :src="toMediaUrl(att.thumbRelPath)"
                  class="absolute inset-0 w-full h-full object-cover opacity-75"
                  @error="fallbackToOriginalImage($event)"
                />
                <div
                  class="relative z-10 w-10 h-10 rounded-full bg-black/70 text-white flex items-center justify-center"
                >
                  <AppIcon name="play" :size="17" />
                </div>
                <span class="relative z-10 text-[11.5px] text-white/85 mt-1.5 px-2 truncate max-w-full">
                  {{ t("notes.clickPlayVideo") }}
                </span>
              </div>

              <!-- Audio inline lightweight bar -->
              <div v-else class="space-y-2">
                <div class="flex items-center gap-2 text-[13px] text-[var(--text-primary)]">
                  <AppIcon name="volume" :size="15" class="text-[var(--accent)]" />
                  <span class="truncate">{{ att.fileName }}</span>
                </div>
                <audio
                  :src="toMediaUrl(att.relPath)"
                  controls
                  preload="none"
                  class="w-full h-8"
                />
              </div>

              <div class="flex items-center justify-between text-[11.5px] text-[var(--text-muted)]">
                <span class="truncate max-w-[70%]">{{ att.fileName }}</span>
                <span>{{ formatBytes(att.byteSize) }}</span>
              </div>

              <button
                v-if="!activeNote.isDeleted"
                type="button"
                :title="t('notes.removeAttachmentTitle')"
                class="absolute top-2 right-2 p-1.5 rounded-lg bg-black/65 text-white/85 hover:text-red-400 opacity-0 group-hover:opacity-100 transition-opacity cursor-pointer"
                @click.stop="removeAttachment(att)"
              >
                <AppIcon name="trash" :size="12" />
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>

    <div
      v-else
      class="flex-1 panel-card flex flex-col items-center justify-center text-[var(--text-muted)] gap-2.5"
    >
      <AppIcon name="note" :size="34" class="opacity-45" />
      <p class="text-[14px]">{{ t("notes.emptyState") }}</p>
    </div>
  </div>
</template>
