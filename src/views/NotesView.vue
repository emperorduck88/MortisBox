<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { api, fallbackToOriginalImage, isTauriEnv, safeListen, toMediaUrl } from "@/api/tauri";
import { useAppStore } from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import { formatBytes, formatRelativeTime } from "@/utils/format";
import {
  getFileExt,
  getFileName,
  isExecutableFilePath,
  NOTE_FILE_CONFIRM_BYTES,
} from "@/utils/fileHelpers";
import {
  buildTodoHtml,
  countNoteTodos,
  extractNotePreviewLines,
  noteContentToEditorHtml,
  serializeEditorHtml,
} from "@/utils/noteEditor";
import type { ImageEditRequest, NoteAttachment, NoteItem } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppModal from "@/components/ui/AppModal.vue";
import type { PreviewMediaPayload } from "@/components/ui/MediaLightbox.vue";

const emit = defineEmits<{
  preview: [media: PreviewMediaPayload];
  editImage: [req: ImageEditRequest];
  createReminderFromNote: [note: NoteItem];
}>();

const appStore = useAppStore();
const toast = useToastStore();
const { t } = useI18n();

const notes = ref<NoteItem[]>([]);
const allAvailableTags = ref<string[]>([]);
const selectedTag = ref("");
const tagsExpanded = ref(false);
const selectedId = ref<string | null>(null);
const multiSelectMode = ref(false);
const checkedIds = ref<Set<string>>(new Set());
const searchQuery = ref("");
const showTrash = ref(false);
const tagInput = ref("");

const checkedNotes = computed(() =>
  notes.value.filter((n) => checkedIds.value.has(n.id))
);
const checkedCount = computed(() => checkedNotes.value.length);
const isAllChecked = computed(
  () => notes.value.length > 0 && checkedCount.value === notes.value.length
);
const isBatchActive = computed(() => multiSelectMode.value && checkedCount.value > 0);
const allCheckedArePinned = computed(
  () => checkedCount.value > 0 && checkedNotes.value.every((n) => n.isPinned)
);
const emptyBodyNotes = computed(() =>
  notes.value.filter((n) => extractNotePreviewLines(n.content).length === 0)
);
const showDeleteHoverMenu = ref(false);
let deleteHoverTimer: number | null = null;

function openDeleteHoverMenu() {
  if (!multiSelectMode.value) return;
  if (deleteHoverTimer) {
    window.clearTimeout(deleteHoverTimer);
    deleteHoverTimer = null;
  }
  showDeleteHoverMenu.value = true;
}

function scheduleCloseDeleteHoverMenu() {
  if (deleteHoverTimer) window.clearTimeout(deleteHoverTimer);
  deleteHoverTimer = window.setTimeout(() => {
    showDeleteHoverMenu.value = false;
    deleteHoverTimer = null;
  }, 150);
}

async function deleteAllEmptyNotes() {
  showDeleteHoverMenu.value = false;
  const targets = emptyBodyNotes.value;
  if (targets.length === 0) {
    toast.info(t("notes.noEmptyNotes"));
    return;
  }
  await flushPendingAutoSave();
  for (const n of targets) {
    if (showTrash.value) {
      await api.permanentDeleteNote(n.id);
    } else {
      await api.softDeleteNote(n.id);
    }
  }
  toast.info(t("notes.deletedEmptyCount", { n: targets.length }));
  checkedIds.value = new Set();
  multiSelectMode.value = false;
  await refresh(false);
}

function toggleMultiSelectMode() {
  multiSelectMode.value = !multiSelectMode.value;
  checkedIds.value = new Set();
  showDeleteHoverMenu.value = false;
}

function toggleCheckNote(id: string) {
  const next = new Set(checkedIds.value);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  checkedIds.value = next;
}

function toggleSelectAllNotes() {
  if (isAllChecked.value) {
    checkedIds.value = new Set();
  } else {
    checkedIds.value = new Set(notes.value.map((n) => n.id));
  }
}

async function handleNoteCardClick(note: NoteItem, ev: MouseEvent) {
  if (multiSelectMode.value) {
    toggleCheckNote(note.id);
    return;
  }
  if (ev.ctrlKey || ev.metaKey) {
    multiSelectMode.value = true;
    checkedIds.value = new Set([note.id]);
    return;
  }
  await selectNote(note.id);
}

// Direct WYSIWYG editor refs & formatting states
const editorRef = ref<HTMLDivElement | null>(null);
const selectedFontSize = ref("14.5px");
const selectedColor = ref("");
const showColorMenu = ref(false);
const fmtState = ref({
  bold: false,
  italic: false,
  underline: false,
  strike: false,
  orderedList: false,
});
let savedRange: Range | null = null;

const FONT_SIZE_OPTIONS = [
  { label: "12px", value: "12px" },
  { label: "14px", value: "14.5px" },
  { label: "16px", value: "16px" },
  { label: "18px", value: "18px" },
  { label: "22px", value: "22px" },
  { label: "26px", value: "26px" },
];

const TEXT_COLORS = [
  "#ef4444",
  "#f97316",
  "#eab308",
  "#22c55e",
  "#0ea5e9",
  "#6366f1",
  "#ec4899",
  "#94a3b8",
];

const activeNote = computed(
  () => notes.value.find((n) => n.id === selectedId.value) ?? null
);

function getNoteTodoStats(note: NoteItem) {
  return countNoteTodos(note.content);
}

function getNoteCardDisplay(note: NoteItem): { heading: string; subline: string } {
  const titleTrimmed = note.title.trim();
  const lines = extractNotePreviewLines(note.content);
  const attachBadge = note.attachments.length
    ? t("notes.attachmentsBadge", { n: note.attachments.length })
    : "";

  if (titleTrimmed) {
    return {
      heading: titleTrimmed,
      subline: lines.join(" ") || attachBadge || t("notes.blankNote"),
    };
  }
  if (lines.length > 0) {
    return {
      heading: lines[0],
      subline: lines.slice(1).join(" ") || attachBadge,
    };
  }
  return {
    heading: t("notes.untitled"),
    subline: attachBadge || t("notes.blankNote"),
  };
}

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
      notes.value[idx].updatedAt = updated.updatedAt;
    }
  } catch {
    // ignore transient save error
  }
}

function syncEditorDomFromNote() {
  const el = editorRef.value;
  if (!el) return;
  el.innerHTML = activeNote.value
    ? noteContentToEditorHtml(activeNote.value.content)
    : "";
}

function syncNoteContentFromDom() {
  const el = editorRef.value;
  if (!el || !activeNote.value || activeNote.value.isDeleted) return;
  activeNote.value.content = serializeEditorHtml(el);
  scheduleAutoSave();
}

watch(
  () => activeNote.value?.id,
  () => {
    showColorMenu.value = false;
    savedRange = null;
    void nextTick(() => {
      syncEditorDomFromNote();
    });
  }
);

function syncTagsFromList(list: NoteItem[]) {
  const set = new Set<string>();
  for (const n of list) {
    for (const tg of n.tags) {
      if (tg.trim()) set.add(tg.trim());
    }
  }
  allAvailableTags.value = Array.from(set).sort((a, b) => a.localeCompare(b));
}

async function refresh(keepSelection = true) {
  try {
    const list = await api.listNotes(searchQuery.value, selectedTag.value, showTrash.value);
    notes.value = list;
    if (!searchQuery.value.trim() && !selectedTag.value && !showTrash.value) {
      syncTagsFromList(list);
    } else if (allAvailableTags.value.length === 0 && !showTrash.value) {
      const full = await api.listNotes("", "", false);
      syncTagsFromList(full);
    }
    const prevId = selectedId.value;
    if (!keepSelection || !list.some((n) => n.id === selectedId.value)) {
      selectedId.value = list[0]?.id ?? null;
    }
    if (prevId === selectedId.value) {
      void nextTick(() => syncEditorDomFromNote());
    }
  } catch {
    notes.value = [];
  }
}

async function focusPendingNoteIfNeeded() {
  const targetId = appStore.pendingNoteId;
  if (!targetId) return;
  appStore.pendingNoteId = null;
  if (showTrash.value || selectedTag.value || searchQuery.value) {
    showTrash.value = false;
    selectedTag.value = "";
    searchQuery.value = "";
  }
  await refresh(false);
  if (notes.value.some((n) => n.id === targetId)) {
    selectedId.value = targetId;
  }
}

watch([searchQuery, selectedTag, showTrash], () => {
  checkedIds.value = new Set();
  void refresh(false);
});

watch(
  () => appStore.pendingNoteId,
  (val) => {
    if (val) void focusPendingNoteIfNeeded();
  }
);

// ==================== WYSIWYG Selection & Formatting ====================

function saveCurrentSelection() {
  const editor = editorRef.value;
  if (!editor) return;
  const sel = window.getSelection();
  if (!sel || sel.rangeCount === 0) return;
  const range = sel.getRangeAt(0);
  if (editor.contains(range.commonAncestorContainer)) {
    savedRange = range.cloneRange();
  }
}

function restoreSelectionOrFocus(): boolean {
  const editor = editorRef.value;
  if (!editor) return false;
  editor.focus();
  const sel = window.getSelection();
  if (!sel) return false;
  if (savedRange && editor.contains(savedRange.commonAncestorContainer)) {
    sel.removeAllRanges();
    sel.addRange(savedRange);
    return true;
  }
  if (sel.rangeCount === 0 || !editor.contains(sel.getRangeAt(0).commonAncestorContainer)) {
    const r = document.createRange();
    r.selectNodeContents(editor);
    r.collapse(false);
    sel.removeAllRanges();
    sel.addRange(r);
  }
  return true;
}

function updateActiveFormattingState() {
  const editor = editorRef.value;
  if (!editor) return;
  const sel = window.getSelection();
  if (!sel || sel.rangeCount === 0 || !editor.contains(sel.anchorNode)) return;
  saveCurrentSelection();
  try {
    fmtState.value = {
      bold: document.queryCommandState("bold"),
      italic: document.queryCommandState("italic"),
      underline: document.queryCommandState("underline"),
      strike: document.queryCommandState("strikeThrough"),
      orderedList: document.queryCommandState("insertOrderedList"),
    };
    const anchorEl =
      sel.anchorNode?.nodeType === Node.ELEMENT_NODE
        ? (sel.anchorNode as HTMLElement)
        : sel.anchorNode?.parentElement;
    if (anchorEl && editor.contains(anchorEl)) {
      const computedFs = window.getComputedStyle(anchorEl).fontSize;
      const numPx = parseFloat(computedFs);
      if (Number.isFinite(numPx)) {
        let closest = FONT_SIZE_OPTIONS[1].value;
        let minDiff = Infinity;
        for (const opt of FONT_SIZE_OPTIONS) {
          const diff = Math.abs(parseFloat(opt.value) - numPx);
          if (diff < minDiff) {
            minDiff = diff;
            closest = opt.value;
          }
        }
        selectedFontSize.value = closest;
      }
    }
  } catch {
    // ignore
  }
}

function execFormat(
  cmd: "bold" | "italic" | "underline" | "strikeThrough" | "insertOrderedList" | "removeFormat"
) {
  if (!activeNote.value || activeNote.value.isDeleted) return;
  if (!restoreSelectionOrFocus()) return;
  try {
    document.execCommand("styleWithCSS", false, "true");
    document.execCommand(cmd, false);
  } catch {
    // ignore
  }
  updateActiveFormattingState();
  syncNoteContentFromDom();
}

function applyFontSize(sizeCss: string) {
  selectedFontSize.value = sizeCss;
  if (!activeNote.value || activeNote.value.isDeleted) return;
  const editor = editorRef.value;
  if (!editor || !restoreSelectionOrFocus()) return;

  const sel = window.getSelection();
  if (!sel || sel.rangeCount === 0) return;
  const range = sel.getRangeAt(0);

  if (range.collapsed) {
    const span = document.createElement("span");
    span.style.fontSize = sizeCss;
    const zwsp = document.createTextNode("\u200B");
    span.appendChild(zwsp);
    range.insertNode(span);
    const nextRange = document.createRange();
    nextRange.setStart(zwsp, 1);
    nextRange.collapse(true);
    sel.removeAllRanges();
    sel.addRange(nextRange);
  } else {
    document.execCommand("styleWithCSS", false, "false");
    document.execCommand("fontSize", false, "7");
    const fonts = editor.querySelectorAll('font[size="7"]');
    fonts.forEach((f) => {
      const span = document.createElement("span");
      span.style.fontSize = sizeCss;
      span.innerHTML = f.innerHTML;
      f.replaceWith(span);
    });
  }
  saveCurrentSelection();
  syncNoteContentFromDom();
}

function applyTextColor(color: string) {
  selectedColor.value = color;
  showColorMenu.value = false;
  if (!activeNote.value || activeNote.value.isDeleted) return;
  if (!restoreSelectionOrFocus()) return;
  try {
    document.execCommand("styleWithCSS", false, "true");
    if (!color) {
      document.execCommand("foreColor", false, "inherit");
    } else {
      document.execCommand("foreColor", false, color);
    }
  } catch {
    // ignore
  }
  saveCurrentSelection();
  syncNoteContentFromDom();
}

function findEnclosingTodo(node: Node | null): HTMLElement | null {
  const editor = editorRef.value;
  let cur: Node | null = node;
  while (cur && cur !== editor) {
    if (cur instanceof HTMLElement && cur.dataset.todo === "1") {
      return cur;
    }
    cur = cur.parentNode;
  }
  return null;
}

function placeCaretInside(el: HTMLElement, atEnd = true) {
  const sel = window.getSelection();
  if (!sel) return;
  const range = document.createRange();
  range.selectNodeContents(el);
  range.collapse(!atEnd);
  sel.removeAllRanges();
  sel.addRange(range);
}

function insertTodoRow() {
  if (!activeNote.value || activeNote.value.isDeleted) return;
  const editor = editorRef.value;
  if (!editor || !restoreSelectionOrFocus()) return;

  const sel = window.getSelection();
  const anchor = sel?.anchorNode ?? null;
  const existingTodo = findEnclosingTodo(anchor);

  const tpl = document.createElement("template");
  tpl.innerHTML = buildTodoHtml("", false);
  const newTodo = tpl.content.firstElementChild as HTMLElement;
  const textEl = newTodo.querySelector(".mb-todo-text") as HTMLElement;

  if (existingTodo) {
    existingTodo.after(newTodo);
  } else if (sel && sel.rangeCount > 0 && editor.contains(sel.getRangeAt(0).commonAncestorContainer)) {
    const range = sel.getRangeAt(0);
    // Find direct child block of editor to insert cleanly after, or convert empty block
    let block: Node | null = range.startContainer;
    while (block && block.parentNode !== editor) {
      block = block.parentNode;
    }
    if (block && block instanceof HTMLElement && block.textContent?.trim() === "") {
      block.replaceWith(newTodo);
    } else if (block) {
      if (block.nextSibling) {
        editor.insertBefore(newTodo, block.nextSibling);
      } else {
        editor.appendChild(newTodo);
      }
    } else {
      editor.appendChild(newTodo);
    }
  } else {
    editor.appendChild(newTodo);
  }

  placeCaretInside(textEl, false);
  saveCurrentSelection();
  syncNoteContentFromDom();
}

function handleEditorClick(e: MouseEvent) {
  const target = e.target as HTMLElement | null;
  if (!target) return;
  // Toggle interactive Todo checkbox on click
  const toggleEl = target.closest('[data-todo-toggle="1"]') as HTMLElement | null;
  if (toggleEl) {
    e.preventDefault();
    e.stopPropagation();
    if (!activeNote.value || activeNote.value.isDeleted) return;
    const todoRow = toggleEl.closest('[data-todo="1"]') as HTMLElement | null;
    if (!todoRow) return;
    todoRow.dataset.checked = todoRow.dataset.checked === "1" ? "0" : "1";
    syncNoteContentFromDom();
    return;
  }
  updateActiveFormattingState();
}

function handleEditorKeyDown(e: KeyboardEvent) {
  if (e.isComposing || !activeNote.value || activeNote.value.isDeleted) return;
  const isMod = (e.ctrlKey || e.metaKey) && !e.altKey;
  const keyLower = e.key.toLowerCase();

  // Standard rich-text keyboard shortcuts
  if (isMod && !e.shiftKey && keyLower === "b") {
    e.preventDefault();
    execFormat("bold");
    return;
  }
  if (isMod && !e.shiftKey && keyLower === "i") {
    e.preventDefault();
    execFormat("italic");
    return;
  }
  if (isMod && !e.shiftKey && keyLower === "u") {
    e.preventDefault();
    execFormat("underline");
    return;
  }
  if (isMod && e.shiftKey && keyLower === "x") {
    e.preventDefault();
    execFormat("strikeThrough");
    return;
  }
  if (isMod && e.shiftKey && keyLower === "t") {
    e.preventDefault();
    insertTodoRow();
    return;
  }
  if (isMod && e.shiftKey && (e.key === "7" || e.key === "&")) {
    e.preventDefault();
    execFormat("insertOrderedList");
    return;
  }

  const sel = window.getSelection();
  const todoRow = findEnclosingTodo(sel?.anchorNode ?? null);
  if (!todoRow || !sel || sel.rangeCount === 0) return;

  const textSpan = todoRow.querySelector(".mb-todo-text") as HTMLElement | null;
  if (!textSpan) return;

  // Enter inside a todo item: empty -> exit todo; non-empty -> create next todo below
  if (e.key === "Enter" && !e.shiftKey) {
    e.preventDefault();
    const curText = (textSpan.textContent ?? "").replace(/\u200B/g, "").trim();
    if (!curText) {
      const normalLine = document.createElement("div");
      normalLine.innerHTML = "<br>";
      todoRow.replaceWith(normalLine);
      placeCaretInside(normalLine, false);
    } else {
      const tpl = document.createElement("template");
      tpl.innerHTML = buildTodoHtml("", false);
      const nextTodo = tpl.content.firstElementChild as HTMLElement;
      todoRow.after(nextTodo);
      const nextText = nextTodo.querySelector(".mb-todo-text") as HTMLElement;
      placeCaretInside(nextText, false);
    }
    syncNoteContentFromDom();
    return;
  }

  // Backspace at very start of a todo item -> unwrap to normal line
  if (e.key === "Backspace" && sel.isCollapsed) {
    const range = sel.getRangeAt(0);
    const probe = document.createRange();
    probe.selectNodeContents(textSpan);
    probe.setEnd(range.startContainer, range.startOffset);
    const beforeLen = probe.toString().replace(/\u200B/g, "").length;
    if (beforeLen === 0) {
      e.preventDefault();
      const normalLine = document.createElement("div");
      normalLine.innerHTML = textSpan.innerHTML || "<br>";
      todoRow.replaceWith(normalLine);
      placeCaretInside(normalLine, false);
      syncNoteContentFromDom();
    }
  }
}

function handleEditorInput() {
  const editor = editorRef.value;
  if (!editor || !activeNote.value || activeNote.value.isDeleted) return;

  // Instant Typora/Notion shortcut: typing "- [ ] " or "[] " turns line into live Todo checkbox
  const sel = window.getSelection();
  if (sel && sel.rangeCount > 0 && !findEnclosingTodo(sel.anchorNode)) {
    const anchor = sel.anchorNode;
    if (anchor && anchor.nodeType === Node.TEXT_NODE) {
      const txt = anchor.textContent ?? "";
      const m = txt.match(/^(\s*(?:-\s*)?\[\s?\]\s)(.*)$/);
      if (m) {
        let block: Node | null = anchor;
        while (block && block.parentNode !== editor) {
          block = block.parentNode;
        }
        const tpl = document.createElement("template");
        tpl.innerHTML = buildTodoHtml(m[2] ? m[2] : "", false);
        const newTodo = tpl.content.firstElementChild as HTMLElement;
        const textEl = newTodo.querySelector(".mb-todo-text") as HTMLElement;
        if (block && block !== editor) {
          block.parentNode?.replaceChild(newTodo, block);
        } else {
          editor.appendChild(newTodo);
        }
        placeCaretInside(textEl, true);
      }
    }
  }

  syncNoteContentFromDom();
}

const attCtxMenu = ref<{ x: number; y: number; att: NoteAttachment } | null>(null);
const attCtxMenuRef = ref<HTMLElement | null>(null);

function closeColorMenuOutside() {
  showColorMenu.value = false;
  attCtxMenu.value = null;
}

function openAttContextMenu(ev: MouseEvent, att: NoteAttachment) {
  if (!activeNote.value || activeNote.value.isDeleted || att.kind !== "image") return;
  ev.preventDefault();
  ev.stopPropagation();
  const estW = 152;
  const estH = 140;
  const pad = 10;
  const clickX = ev.clientX;
  const clickY = ev.clientY;
  attCtxMenu.value = {
    x:
      clickX + estW > window.innerWidth - pad
        ? Math.max(pad, window.innerWidth - estW - pad)
        : clickX,
    y:
      clickY + estH > window.innerHeight - pad
        ? Math.max(pad, clickY - estH)
        : clickY,
    att,
  };
  void nextTick(() => {
    const el = attCtxMenuRef.value;
    if (!el || !attCtxMenu.value) return;
    const rect = el.getBoundingClientRect();
    let x = clickX;
    let y = clickY;
    if (x + rect.width > window.innerWidth - pad) {
      x = Math.max(pad, window.innerWidth - rect.width - pad);
    }
    if (y + rect.height > window.innerHeight - pad) {
      y = Math.max(pad, clickY - rect.height);
    }
    attCtxMenu.value = { ...attCtxMenu.value, x, y };
  });
}

function handleEditAttachment(att: NoteAttachment) {
  if (!activeNote.value || activeNote.value.isDeleted || att.kind !== "image") return;
  attCtxMenu.value = null;
  emit("editImage", {
    relPath: att.relPath,
    title: att.fileName,
    source: { kind: "noteAttachment", id: att.id },
  });
}

function onAttWindowKeyDown(ev: KeyboardEvent) {
  if (ev.key === "Escape" && attCtxMenu.value) {
    ev.preventDefault();
    ev.stopPropagation();
    attCtxMenu.value = null;
  }
}

let unlistenDragDrop: (() => void) | null = null;
let unlistenNotesUpdated: (() => void) | null = null;

interface PendingLargeFiles {
  noteId: string;
  mode: "path" | "file";
  items: { name: string; byteSize: number; path?: string; file?: File }[];
}

const pendingLargeFiles = ref<PendingLargeFiles | null>(null);
const pendingExecAtt = ref<NoteAttachment | null>(null);

function attachmentExtBadge(att: NoteAttachment): string {
  const ext = getFileExt(att.fileName || att.relPath);
  return ext ? ext.toUpperCase() : t("notes.fileFallback");
}

async function executeOpenAttachment(att: NoteAttachment) {
  try {
    await api.openLocalPath(att.relPath);
    toast.success(t("clipboard.openedToast", { name: att.fileName }));
  } catch (err) {
    toast.error(t("clipboard.openFileFailed", { err: String(err) }));
  }
}

function requestOpenAttachment(att: NoteAttachment) {
  if (isExecutableFilePath(att.fileName || att.relPath)) {
    pendingExecAtt.value = att;
    return;
  }
  void executeOpenAttachment(att);
}

async function handleRevealAttachment(att: NoteAttachment) {
  try {
    await api.openFolderInExplorer(att.relPath);
    toast.info(t("clipboard.revealedToast", { name: att.fileName }));
  } catch (err) {
    toast.error(t("clipboard.revealFailed", { err: String(err) }));
  }
}

function confirmExecAttRun() {
  const att = pendingExecAtt.value;
  pendingExecAtt.value = null;
  if (att) {
    void executeOpenAttachment(att);
  }
}

function confirmExecAttReveal() {
  const att = pendingExecAtt.value;
  pendingExecAtt.value = null;
  if (att) {
    void handleRevealAttachment(att);
  }
}

async function attachPathsImmediate(noteId: string, paths: string[]) {
  if (paths.length === 0) return;
  let added = 0;
  for (const p of paths) {
    try {
      const att = await api.addNoteAttachmentFromPath(noteId, p);
      if (activeNote.value && activeNote.value.id === noteId) {
        activeNote.value.attachments.push(att);
      }
      added++;
    } catch (err) {
      toast.error(t("notes.addMediaFailed", { err: String(err) }));
    }
  }
  if (added > 0) {
    toast.success(t("notes.archivedCount", { n: added }));
  }
}

async function attachPathsWithSizeCheck(noteId: string, rawPaths: string[]) {
  if (rawPaths.length === 0) return;
  let statuses: { path: string; exists: boolean; isDir: boolean; byteSize: number }[] = [];
  try {
    statuses = await api.inspectLocalPaths(rawPaths);
  } catch {
    await attachPathsImmediate(noteId, rawPaths);
    return;
  }
  const normal: string[] = [];
  const large: { name: string; byteSize: number; path: string }[] = [];
  for (const p of rawPaths) {
    const st = statuses.find((x) => x.path === p);
    if (st && st.isDir) {
      continue;
    }
    if (st && st.byteSize > NOTE_FILE_CONFIRM_BYTES) {
      large.push({ name: getFileName(p), byteSize: st.byteSize, path: p });
    } else {
      normal.push(p);
    }
  }
  if (normal.length > 0) {
    await attachPathsImmediate(noteId, normal);
  }
  if (large.length > 0) {
    pendingLargeFiles.value = { noteId, mode: "path", items: large };
  }
}

async function attachBrowserFilesImmediate(noteId: string, files: File[]) {
  for (const file of files) {
    try {
      const buffer = await file.arrayBuffer();
      const bytes = new Uint8Array(buffer);
      let binary = "";
      const chunk = 0x8000;
      for (let i = 0; i < bytes.length; i += chunk) {
        binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
      }
      const b64 = btoa(binary);
      const mimeType = file.type || "application/octet-stream";
      const fallbackExt = mimeType.includes("/") ? mimeType.split("/")[1] : "bin";
      const fileName = file.name || `pasted_${Date.now()}.${fallbackExt || "bin"}`;
      const att = await api.addNoteAttachmentFromBytes(noteId, fileName, mimeType, b64);
      if (activeNote.value && activeNote.value.id === noteId) {
        activeNote.value.attachments.push(att);
      }
      toast.success(t("notes.savedAttachment", { name: fileName }));
    } catch (err) {
      toast.error(t("notes.saveMediaFailed", { err: String(err) }));
    }
  }
}

async function confirmInsertLargeFiles() {
  const pending = pendingLargeFiles.value;
  pendingLargeFiles.value = null;
  if (!pending) return;
  if (pending.mode === "path") {
    const paths = pending.items.map((x) => x.path).filter((p): p is string => Boolean(p));
    await attachPathsImmediate(pending.noteId, paths);
  } else {
    const files = pending.items.map((x) => x.file).filter((f): f is File => Boolean(f));
    await attachBrowserFilesImmediate(pending.noteId, files);
  }
}

onMounted(async () => {
  window.addEventListener("pointerdown", closeColorMenuOutside);
  window.addEventListener("keydown", onAttWindowKeyDown, true);
  window.addEventListener("resize", closeColorMenuOutside);
  document.addEventListener("selectionchange", updateActiveFormattingState);
  if (appStore.pendingNoteId) {
    await focusPendingNoteIfNeeded();
  } else {
    void refresh(false);
  }
  unlistenNotesUpdated = await safeListen("notes-updated", () => {
    void (async () => {
      await flushPendingAutoSave();
      await refresh(true);
    })();
  });
  if (isTauriEnv()) {
    try {
      unlistenDragDrop = await getCurrentWindow().onDragDropEvent(async (ev) => {
        if (ev.payload.type !== "drop" || !activeNote.value || activeNote.value.isDeleted) {
          return;
        }
        await attachPathsWithSizeCheck(activeNote.value.id, ev.payload.paths);
      });
    } catch {
      // fallback to DOM drop
    }
  }
});

onBeforeUnmount(() => {
  if (deleteHoverTimer) window.clearTimeout(deleteHoverTimer);
  window.removeEventListener("pointerdown", closeColorMenuOutside);
  window.removeEventListener("keydown", onAttWindowKeyDown, true);
  window.removeEventListener("resize", closeColorMenuOutside);
  document.removeEventListener("selectionchange", updateActiveFormattingState);
  unlistenDragDrop?.();
  unlistenNotesUpdated?.();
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
    if (!allAvailableTags.value.includes(val)) {
      allAvailableTags.value = [...allAvailableTags.value, val].sort((a, b) => a.localeCompare(b));
    }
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
  if (isBatchActive.value) {
    const targets = checkedNotes.value;
    if (targets.length === 0) return;
    await flushPendingAutoSave();
    const nextPinned = !allCheckedArePinned.value;
    for (const n of targets) {
      n.isPinned = nextPinned;
      await api.upsertNote({
        id: n.id,
        title: n.title,
        content: n.content,
        tags: [...n.tags],
        isPinned: nextPinned,
      });
    }
    toast.success(
      nextPinned
        ? t("notes.batchPinned", { n: targets.length })
        : t("notes.batchUnpinned", { n: targets.length })
    );
    checkedIds.value = new Set();
    multiSelectMode.value = false;
    await refresh(true);
    return;
  }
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
          name: t("notes.allFilesFilter"),
          extensions: ["*"],
        },
        {
          name: t("notes.mediaFilter"),
          extensions: [
            "png", "jpg", "jpeg", "webp", "gif", "bmp",
            "mp4", "mov", "webm", "mkv", "avi",
            "mp3", "m4a", "wav", "ogg", "flac", "aac",
          ],
        },
      ],
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    await attachPathsWithSizeCheck(activeNote.value.id, paths);
  } catch (err) {
    toast.error(t("notes.addMediaFailed", { err: String(err) }));
  }
}

async function ingestFileList(files: File[]) {
  if (!activeNote.value || activeNote.value.isDeleted) return;
  const noteId = activeNote.value.id;
  const normal: File[] = [];
  const large: { name: string; byteSize: number; file: File }[] = [];
  for (const file of files) {
    if (file.size > NOTE_FILE_CONFIRM_BYTES) {
      large.push({
        name: file.name || t("notes.fileFallback"),
        byteSize: file.size,
        file,
      });
    } else {
      normal.push(file);
    }
  }
  if (normal.length > 0) {
    await attachBrowserFilesImmediate(noteId, normal);
  }
  if (large.length > 0) {
    pendingLargeFiles.value = { noteId, mode: "file", items: large };
  }
}

async function handlePaste(e: ClipboardEvent) {
  if (!activeNote.value || activeNote.value.isDeleted) return;
  const files = Array.from(e.clipboardData?.files ?? []);
  if (files.length > 0) {
    e.preventDefault();
    await ingestFileList(files);
    return;
  }
  // Inside WYSIWYG body, paste clean plain text so external website styles never pollute the theme
  if (editorRef.value && editorRef.value.contains(e.target as Node | null)) {
    const plain = e.clipboardData?.getData("text/plain");
    if (plain !== undefined) {
      e.preventDefault();
      document.execCommand("insertText", false, plain);
      syncNoteContentFromDom();
    }
  }
}

async function handleDrop(e: DragEvent) {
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
  if (isBatchActive.value) {
    const ids = checkedNotes.value.map((n) => n.id);
    if (ids.length === 0) return;
    await flushPendingAutoSave();
    for (const id of ids) {
      await api.softDeleteNote(id);
    }
    toast.info(t("notes.batchMovedToTrash", { n: ids.length }));
    checkedIds.value = new Set();
    multiSelectMode.value = false;
    await refresh(false);
    return;
  }
  if (!activeNote.value) return;
  await api.softDeleteNote(activeNote.value.id);
  toast.info(t("notes.movedToTrash"));
  await refresh(false);
}

async function restoreFromTrash() {
  if (isBatchActive.value) {
    const ids = checkedNotes.value.map((n) => n.id);
    if (ids.length === 0) return;
    for (const id of ids) {
      await api.restoreNote(id);
    }
    toast.success(t("notes.batchRestored", { n: ids.length }));
    checkedIds.value = new Set();
    multiSelectMode.value = false;
    await refresh(false);
    return;
  }
  if (!activeNote.value) return;
  await api.restoreNote(activeNote.value.id);
  toast.success(t("notes.restored"));
  await refresh(false);
}

async function deletePermanently() {
  if (isBatchActive.value) {
    const ids = checkedNotes.value.map((n) => n.id);
    if (ids.length === 0) return;
    for (const id of ids) {
      await api.permanentDeleteNote(id);
    }
    toast.info(t("notes.batchDeletedPermanent", { n: ids.length }));
    checkedIds.value = new Set();
    multiSelectMode.value = false;
    await refresh(false);
    return;
  }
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
      <div class="flex items-center justify-between gap-2">
        <h1 class="text-[20px] font-bold tracking-tight text-[var(--text-primary)]">
          {{ t("notes.title") }}
        </h1>
        <div class="flex items-center gap-1.5">
          <template v-if="multiSelectMode">
            <AppButton size="xs" variant="ghost" @click="toggleSelectAllNotes">
              {{ isAllChecked ? t("notes.unselectAll") : t("notes.selectAll") }}
            </AppButton>
            <AppButton size="xs" variant="secondary" active @click="toggleMultiSelectMode">
              {{ t("notes.exitMultiSelect") }}
            </AppButton>
          </template>
          <template v-else>
            <AppButton
              v-if="notes.length > 0"
              size="xs"
              variant="ghost"
              @click="toggleMultiSelectMode"
            >
              {{ t("notes.multiSelect") }}
            </AppButton>
            <AppButton variant="primary" size="xs" :title="t('notes.newTitle')" @click="createNote">
              <AppIcon name="plus" :size="14" /> {{ t("notes.new") }}
            </AppButton>
          </template>
        </div>
      </div>

      <div
        class="flex items-center gap-2 px-3 h-9 rounded-[10px] bg-[var(--bg-surface)] border border-[var(--border-subtle)] focus-within:border-[var(--accent)] transition-colors"
      >
        <AppIcon name="search" :size="14" class="text-[var(--text-muted)]" />
        <input
          v-model="searchQuery"
          type="text"
          :aria-label="t('notes.searchPlaceholder')"
          class="w-full bg-transparent outline-none text-[13.5px] text-[var(--text-primary)]"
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

        <!-- Collapsible Tag Filter Toggle -->
        <button
          v-else-if="!showTrash && allAvailableTags.length > 0"
          type="button"
          class="inline-flex items-center gap-1 px-2 py-1 rounded-lg text-[11.5px] cursor-pointer transition-colors"
          :class="
            selectedTag
              ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-medium'
              : 'text-[var(--text-muted)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
          "
          :title="t('notes.tagsToggleTitle')"
          @click="tagsExpanded = !tagsExpanded"
        >
          <span>#{{ selectedTag || t("notes.tagsFilter") }}</span>
          <span class="text-[10px] leading-none">{{ tagsExpanded ? "▴" : "▾" }}</span>
        </button>
      </div>

      <!-- Collapsible Tag Filter Pills -->
      <div
        v-if="!showTrash && allAvailableTags.length > 0 && tagsExpanded"
        class="flex flex-wrap items-center gap-1 max-h-20 overflow-y-auto pr-0.5"
      >
        <button
          type="button"
          class="px-2 py-0.5 rounded-full text-[11.5px] cursor-pointer transition-colors"
          :class="
            selectedTag === ''
              ? 'bg-[var(--accent)] text-white font-medium'
              : 'bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
          "
          @click="selectedTag = ''"
        >
          {{ t("notes.allTags") }}
        </button>
        <button
          v-for="tg in allAvailableTags"
          :key="tg"
          type="button"
          class="px-2 py-0.5 rounded-full text-[11.5px] cursor-pointer transition-colors"
          :class="
            selectedTag === tg
              ? 'bg-[var(--accent)] text-white font-medium'
              : 'bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
          "
          @click="selectedTag = selectedTag === tg ? '' : tg"
        >
          #{{ tg }}
        </button>
      </div>

      <div class="flex-1 overflow-y-auto space-y-2 pr-0.5">
        <div
          v-for="note in notes"
          :key="note.id"
          class="p-3 rounded-xl border cursor-pointer transition-all"
          :class="
            (multiSelectMode && checkedIds.has(note.id)) || (!multiSelectMode && selectedId === note.id)
              ? 'bg-[var(--accent-soft)] border-[var(--accent)]/45'
              : 'bg-[var(--bg-surface)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]'
          "
          @click="handleNoteCardClick(note, $event)"
        >
          <div class="flex items-center justify-between gap-1.5">
            <span class="text-[14px] font-semibold truncate text-[var(--text-primary)]">
              {{ getNoteCardDisplay(note).heading }}
            </span>
            <AppIcon
              v-if="note.isPinned"
              name="arrow-to-top"
              :size="12"
              :filled="true"
              class="text-[var(--accent)] shrink-0"
            />
          </div>
          <p
            v-if="getNoteCardDisplay(note).subline"
            class="text-[12.5px] text-[var(--text-secondary)] truncate mt-1"
          >
            {{ getNoteCardDisplay(note).subline }}
          </p>
          <div class="flex items-center justify-between mt-2 text-[11.5px] text-[var(--text-muted)] gap-2">
            <span class="truncate">{{ formatRelativeTime(note.updatedAt) }}</span>
            <div class="flex items-center gap-2 shrink-0">
              <span v-if="note.attachments.length > 0" class="inline-flex items-center gap-0.5">
                <AppIcon name="paperclip" :size="11" />{{ note.attachments.length }}
              </span>
              <span
                v-if="getNoteTodoStats(note).total > 0"
                class="font-mono font-semibold text-[11px] px-1.5 py-0.5 rounded-md leading-none"
                :class="
                  getNoteTodoStats(note).done === getNoteTodoStats(note).total
                    ? 'bg-[var(--success)]/15 text-[var(--success)]'
                    : 'bg-[var(--bg-elevated)] text-[var(--text-secondary)]'
                "
              >
                {{ getNoteTodoStats(note).done }}/{{ getNoteTodoStats(note).total }}
              </span>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Right direct WYSIWYG rich media editor -->
    <div
      v-if="activeNote"
      class="flex-1 panel-card flex flex-col min-w-0 overflow-hidden"
      @paste="handlePaste"
      @dragover.prevent
      @drop.prevent="handleDrop"
    >
      <!-- Compact 2-row Editor Header (Row 1: Note Actions; Row 2: Rich Formatting) -->
      <div class="border-b border-[var(--border-subtle)] select-none">
        <!-- Row 1: Actions -->
        <div class="flex items-center justify-between px-4 py-2 gap-2">
          <div class="text-[12px] text-[var(--danger)] font-medium min-w-0 truncate">
            <span v-if="activeNote.isDeleted">{{ t("notes.trashReadonly") }}</span>
          </div>
          <div class="flex items-center gap-1 shrink-0">
            <template v-if="!activeNote.isDeleted">
              <AppButton size="xs" @click="pickMediaFiles">
                <AppIcon name="file" :size="13" /> {{ t("notes.insertMedia") }}
              </AppButton>
              <AppButton
                size="xs"
                variant="ghost"
                :active="isBatchActive ? allCheckedArePinned : activeNote.isPinned"
                :title="t('common.pin')"
                @click="togglePin"
              >
                <AppIcon
                  name="arrow-to-top"
                  :size="14"
                  :filled="isBatchActive ? allCheckedArePinned : activeNote.isPinned"
                />
                <span v-if="isBatchActive" class="font-mono text-[11px]">{{ checkedCount }}</span>
              </AppButton>
              <AppButton
                size="xs"
                variant="ghost"
                :disabled="isBatchActive"
                :title="t('notes.toReminderTitle')"
                @click="emit('createReminderFromNote', activeNote)"
              >
                <AppIcon name="bell" :size="14" />
              </AppButton>
              <div
                class="relative"
                @mouseenter="openDeleteHoverMenu"
                @mouseleave="scheduleCloseDeleteHoverMenu"
              >
                <AppButton size="xs" variant="ghost" :title="t('notes.moveToTrashTitle')" @click="moveToTrash">
                  <AppIcon name="trash" :size="14" />
                  <span v-if="isBatchActive" class="font-mono text-[11px]">{{ checkedCount }}</span>
                </AppButton>
                <div
                  v-if="multiSelectMode && showDeleteHoverMenu"
                  class="absolute right-0 top-8 z-30 py-1 px-1 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-xl whitespace-nowrap"
                >
                  <button
                    type="button"
                    class="w-full px-2.5 py-1.5 rounded-lg text-left text-[12px] text-[var(--danger)] hover:bg-[var(--danger)]/12 cursor-pointer flex items-center gap-2 disabled:opacity-45 disabled:cursor-not-allowed"
                    :disabled="emptyBodyNotes.length === 0"
                    @click="deleteAllEmptyNotes"
                  >
                    <AppIcon name="trash" :size="12" />
                    <span>{{ t("notes.deleteEmptyNotes") }}</span>
                    <span class="font-mono text-[11px] opacity-80">({{ emptyBodyNotes.length }})</span>
                  </button>
                </div>
              </div>
            </template>
            <template v-else>
              <AppButton size="xs" variant="primary" @click="restoreFromTrash">
                {{ t("notes.restore") }}<template v-if="isBatchActive"> ({{ checkedCount }})</template>
              </AppButton>
              <div
                class="relative"
                @mouseenter="openDeleteHoverMenu"
                @mouseleave="scheduleCloseDeleteHoverMenu"
              >
                <AppButton size="xs" variant="danger" @click="deletePermanently">
                  {{ t("notes.deletePermanent") }}<template v-if="isBatchActive"> ({{ checkedCount }})</template>
                </AppButton>
                <div
                  v-if="multiSelectMode && showDeleteHoverMenu"
                  class="absolute right-0 top-8 z-30 py-1 px-1 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-xl whitespace-nowrap"
                >
                  <button
                    type="button"
                    class="w-full px-2.5 py-1.5 rounded-lg text-left text-[12px] text-[var(--danger)] hover:bg-[var(--danger)]/12 cursor-pointer flex items-center gap-2 disabled:opacity-45 disabled:cursor-not-allowed"
                    :disabled="emptyBodyNotes.length === 0"
                    @click="deleteAllEmptyNotes"
                  >
                    <AppIcon name="trash" :size="12" />
                    <span>{{ t("notes.deleteEmptyNotes") }}</span>
                    <span class="font-mono text-[11px] opacity-80">({{ emptyBodyNotes.length }})</span>
                  </button>
                </div>
              </div>
            </template>
          </div>
        </div>

        <!-- Row 2: Formatting Toolbar (Bold, Italic, Underline, Strike, Font Size, Color, Todo, Clear) -->
        <div
          v-if="!activeNote.isDeleted"
          class="flex flex-wrap items-center gap-1 px-4 py-1.5 border-t border-[var(--border-subtle)]/70 bg-[var(--bg-elevated)]/35"
        >
          <button
            type="button"
            :title="t('notes.fmtBold')"
            class="w-7 h-7 rounded-md text-[13px] font-bold flex items-center justify-center cursor-pointer transition-colors"
            :class="
              fmtState.bold
                ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
            "
            @mousedown.prevent="execFormat('bold')"
          >
            B
          </button>
          <button
            type="button"
            :title="t('notes.fmtItalic')"
            class="w-7 h-7 rounded-md text-[13px] italic font-serif flex items-center justify-center cursor-pointer transition-colors"
            :class="
              fmtState.italic
                ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
            "
            @mousedown.prevent="execFormat('italic')"
          >
            I
          </button>
          <button
            type="button"
            :title="t('notes.fmtUnderline')"
            class="w-7 h-7 rounded-md text-[13px] underline flex items-center justify-center cursor-pointer transition-colors"
            :class="
              fmtState.underline
                ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
            "
            @mousedown.prevent="execFormat('underline')"
          >
            U
          </button>
          <button
            type="button"
            :title="t('notes.fmtStrike')"
            class="w-7 h-7 rounded-md text-[13px] line-through flex items-center justify-center cursor-pointer transition-colors"
            :class="
              fmtState.strike
                ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
            "
            @mousedown.prevent="execFormat('strikeThrough')"
          >
            S
          </button>

          <div class="w-px h-4 bg-[var(--border-subtle)] mx-1" />

          <!-- Font Size Selector -->
          <select
            :value="selectedFontSize"
            :title="t('notes.fmtFontSize')"
            class="h-7 px-2 rounded-md bg-[var(--bg-surface)] border border-[var(--border-subtle)] text-[12px] font-mono outline-none cursor-pointer"
            @mousedown="saveCurrentSelection"
            @change="applyFontSize(($event.target as HTMLSelectElement).value)"
          >
            <option v-for="opt in FONT_SIZE_OPTIONS" :key="opt.value" :value="opt.value">
              {{ opt.label }}
            </option>
          </select>

          <!-- Text Color Swatch Popover -->
          <div class="relative" @pointerdown.stop>
            <button
              type="button"
              :title="t('notes.fmtColor')"
              class="h-7 px-2 rounded-md flex items-center gap-1 text-[12.5px] font-semibold text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] cursor-pointer transition-colors"
              @mousedown.prevent="
                saveCurrentSelection();
                showColorMenu = !showColorMenu;
              "
            >
              <span>A</span>
              <span
                class="w-3.5 h-1 rounded-full block"
                :style="{ backgroundColor: selectedColor || 'var(--text-primary)' }"
              />
            </button>

            <div
              v-if="showColorMenu"
              class="absolute left-0 top-8 z-30 p-2 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] shadow-xl w-44 space-y-2"
            >
              <div class="grid grid-cols-4 gap-1.5">
                <button
                  v-for="c in TEXT_COLORS"
                  :key="c"
                  type="button"
                  class="w-7 h-7 rounded-lg border cursor-pointer transition-transform hover:scale-105"
                  :class="selectedColor === c ? 'border-white ring-2 ring-[var(--accent)]' : 'border-white/20'"
                  :style="{ backgroundColor: c }"
                  :title="c"
                  @mousedown.prevent="applyTextColor(c)"
                />
              </div>
              <div class="flex items-center justify-between pt-1 border-t border-[var(--border-subtle)]">
                <button
                  type="button"
                  class="text-[11.5px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
                  @mousedown.prevent="applyTextColor('')"
                >
                  {{ t("notes.fmtColorDefault") }}
                </button>
                <input
                  type="color"
                  :value="selectedColor || '#0a84ff'"
                  class="w-6 h-5 rounded cursor-pointer bg-transparent border-0"
                  @input="applyTextColor(($event.target as HTMLInputElement).value)"
                />
              </div>
            </div>
          </div>

          <div class="w-px h-4 bg-[var(--border-subtle)] mx-1" />

          <!-- Insert Numbered List -->
          <button
            type="button"
            :title="t('notes.fmtOrderedListTitle')"
            class="h-7 px-2 rounded-md inline-flex items-center gap-1 text-[12px] font-medium cursor-pointer transition-colors"
            :class="
              fmtState.orderedList
                ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
            "
            @mousedown.prevent="execFormat('insertOrderedList')"
          >
            <span>{{ t("notes.fmtOrderedList") }}</span>
          </button>

          <!-- Insert Interactive Todo -->
          <button
            type="button"
            :title="t('notes.fmtTodoTitle')"
            class="h-7 px-2 rounded-md inline-flex items-center gap-1 text-[12px] font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] cursor-pointer transition-colors"
            @mousedown.prevent="insertTodoRow"
          >
            <AppIcon name="check-square" :size="13" />
            <span>{{ t("notes.insertTodo") }}</span>
          </button>

          <button
            type="button"
            :title="t('notes.fmtClear')"
            class="h-7 px-2 rounded-md text-[11.5px] text-[var(--text-muted)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] cursor-pointer transition-colors ml-auto"
            @mousedown.prevent="execFormat('removeFormat')"
          >
            {{ t("notes.fmtClear") }}
          </button>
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

        <!-- Direct WYSIWYG rendered editing surface -->
        <div
          ref="editorRef"
          :contenteditable="!activeNote.isDeleted"
          :data-placeholder="t('notes.contentPlaceholder')"
          class="note-wysiwyg min-h-[210px] text-[14.5px] text-[var(--text-primary)] selectable"
          @input="handleEditorInput"
          @click="handleEditorClick"
          @keydown="handleEditorKeyDown"
          @keyup="updateActiveFormattingState"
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
              <img
                v-if="att.kind === 'image'"
                :src="toMediaUrl(att.thumbRelPath || att.relPath)"
                class="w-full h-32 object-cover rounded-lg cursor-pointer bg-black/25"
                @error="fallbackToOriginalImage($event, att.relPath)"
                @contextmenu="openAttContextMenu($event, att)"
                @click="
                  emit('preview', {
                    kind: 'image',
                    relPath: att.relPath,
                    title: att.fileName,
                    editSource: activeNote.isDeleted
                      ? undefined
                      : { kind: 'noteAttachment', id: att.id },
                    readonly: activeNote.isDeleted,
                  })
                "
              />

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

              <div v-else-if="att.kind === 'audio'" class="space-y-2">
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

              <div
                v-else
                class="flex items-center gap-3 min-h-[72px] rounded-lg px-2.5 py-2 bg-[var(--bg-surface)]/70 border border-[var(--border-subtle)] cursor-pointer hover:border-[var(--border-strong)] transition-colors select-none"
                :title="t('clipboard.dblClickOpenTitle')"
                @dblclick="requestOpenAttachment(att)"
              >
                <div
                  class="w-10 h-10 rounded-lg border border-[var(--border-subtle)] flex items-center justify-center shrink-0"
                  :class="
                    isExecutableFilePath(att.fileName || att.relPath)
                      ? 'bg-[var(--warning)]/12 text-[var(--warning)]'
                      : 'bg-[var(--bg-elevated)] text-[var(--text-primary)]'
                  "
                >
                  <AppIcon
                    :name="isExecutableFilePath(att.fileName || att.relPath) ? 'terminal' : 'file'"
                    :size="18"
                  />
                </div>
                <div class="min-w-0 flex-1">
                  <div class="flex items-center gap-1.5 min-w-0">
                    <span class="text-[13px] font-medium text-[var(--text-primary)] truncate">
                      {{ att.fileName }}
                    </span>
                    <span
                      class="px-1.5 py-0.5 rounded bg-[var(--bg-elevated)] text-[var(--text-muted)] text-[11px] font-mono shrink-0"
                    >
                      {{ attachmentExtBadge(att) }}
                    </span>
                  </div>
                  <div class="flex items-center gap-1.5 mt-0.5 text-[11.5px] text-[var(--text-muted)]">
                    <span>{{ formatBytes(att.byteSize) }}</span>
                    <span
                      v-if="isExecutableFilePath(att.fileName || att.relPath)"
                      class="px-1 rounded bg-[var(--warning)]/15 text-[var(--warning)]"
                    >
                      {{ t("clipboard.scriptBadge") }}
                    </span>
                  </div>
                </div>
              </div>

              <div
                v-if="att.kind !== 'file'"
                class="flex items-center justify-between text-[11.5px] text-[var(--text-muted)]"
              >
                <span class="truncate max-w-[70%]">{{ att.fileName }}</span>
                <span>{{ formatBytes(att.byteSize) }}</span>
              </div>

              <div
                v-if="!activeNote.isDeleted"
                class="absolute top-2 right-2 flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity"
              >
                <button
                  v-if="att.kind === 'file'"
                  type="button"
                  :title="t('notes.openAttachmentTitle')"
                  class="p-1.5 rounded-lg bg-black/65 text-white/85 hover:text-[var(--accent)] cursor-pointer"
                  @click.stop="requestOpenAttachment(att)"
                >
                  <AppIcon name="external-link" :size="12" />
                </button>
                <button
                  v-if="att.kind === 'file'"
                  type="button"
                  :title="t('notes.revealAttachmentTitle')"
                  class="p-1.5 rounded-lg bg-black/65 text-white/85 hover:text-[var(--accent)] cursor-pointer"
                  @click.stop="handleRevealAttachment(att)"
                >
                  <AppIcon name="folder-open" :size="12" />
                </button>
                <button
                  v-if="att.kind === 'image'"
                  type="button"
                  :title="t('notes.editAttachmentTitle')"
                  class="p-1.5 rounded-lg bg-black/65 text-white/85 hover:text-[var(--accent)] cursor-pointer"
                  @click.stop="handleEditAttachment(att)"
                >
                  <AppIcon name="edit" :size="12" />
                </button>
                <button
                  type="button"
                  :title="t('notes.removeAttachmentTitle')"
                  class="p-1.5 rounded-lg bg-black/65 text-white/85 hover:text-red-400 cursor-pointer"
                  @click.stop="removeAttachment(att)"
                >
                  <AppIcon name="trash" :size="12" />
                </button>
              </div>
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

    <!-- Image Attachment Context Menu -->
    <Teleport to="body">
      <div
        v-if="attCtxMenu"
        ref="attCtxMenuRef"
        class="fixed z-50 w-max min-w-[144px] max-w-[calc(100vw-20px)] py-1.5 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-strong)] text-[12.5px] text-[var(--text-primary)]"
        style="box-shadow: var(--shadow-popover)"
        :style="{ left: `${attCtxMenu.x}px`, top: `${attCtxMenu.y}px` }"
        @pointerdown.stop
        @click.stop
        @contextmenu.prevent
      >
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="
            () => {
              const att = attCtxMenu?.att;
              attCtxMenu = null;
              if (!att || !activeNote) return;
              emit('preview', {
                kind: 'image',
                relPath: att.relPath,
                title: att.fileName,
                editSource: activeNote.isDeleted
                  ? undefined
                  : { kind: 'noteAttachment', id: att.id },
                readonly: activeNote.isDeleted,
              });
            }
          "
        >
          <AppIcon name="media" :size="13" />
          <span>{{ t("common.preview") }}</span>
        </button>
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="attCtxMenu && handleEditAttachment(attCtxMenu.att)"
        >
          <AppIcon name="edit" :size="13" />
          <span>{{ t("notes.editAttachmentTitle") }}</span>
        </button>
        <div class="my-1 border-t border-[var(--border-subtle)]" />
        <button
          type="button"
          class="flex items-center gap-2 w-full px-3 py-1.5 text-left whitespace-nowrap text-[var(--danger)] hover:bg-[var(--bg-hover)] cursor-pointer"
          @click="
            () => {
              const att = attCtxMenu?.att;
              attCtxMenu = null;
              if (att) void removeAttachment(att);
            }
          "
        >
          <AppIcon name="trash" :size="13" />
          <span>{{ t("notes.removeAttachmentTitle") }}</span>
        </button>
      </div>
    </Teleport>

    <!-- >100 MB attachment confirmation dialog -->
    <AppModal
      :open="Boolean(pendingLargeFiles)"
      :title="t('notes.largeFileConfirmTitle')"
      width-class="max-w-md"
      @close="pendingLargeFiles = null"
    >
      <div class="space-y-3">
        <div class="flex items-start gap-3">
          <div
            class="w-9 h-9 rounded-lg bg-[var(--warning)]/15 text-[var(--warning)] flex items-center justify-center shrink-0"
          >
            <AppIcon name="alert-triangle" :size="18" />
          </div>
          <div class="min-w-0 space-y-1.5">
            <p class="text-[13px] text-[var(--text-secondary)] leading-relaxed">
              {{ t("notes.largeFileConfirmDesc") }}
            </p>
            <p
              v-if="pendingLargeFiles?.mode === 'file'"
              class="text-[12px] text-[var(--text-muted)]"
            >
              {{ t("notes.largeFilePasteNote") }}
            </p>
          </div>
        </div>
        <div
          class="rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] p-2.5 space-y-1.5 max-h-40 overflow-y-auto"
        >
          <div
            v-for="(item, idx) in pendingLargeFiles?.items ?? []"
            :key="`${item.name}-${idx}`"
            class="flex items-center justify-between gap-3 text-[12.5px]"
          >
            <span class="font-mono text-[var(--text-primary)] truncate">{{ item.name }}</span>
            <span class="text-[var(--warning)] font-mono shrink-0">
              {{ formatBytes(item.byteSize) }}
            </span>
          </div>
        </div>
      </div>
      <template #footer>
        <AppButton size="sm" @click="pendingLargeFiles = null">
          {{ t("common.cancel") }}
        </AppButton>
        <AppButton size="sm" variant="primary" @click="confirmInsertLargeFiles">
          {{ t("notes.largeFileConfirmBtn") }}
        </AppButton>
      </template>
    </AppModal>

    <!-- Executable attachment confirmation dialog -->
    <AppModal
      :open="Boolean(pendingExecAtt)"
      :title="t('clipboard.execConfirmTitle')"
      width-class="max-w-md"
      @close="pendingExecAtt = null"
    >
      <div class="flex items-start gap-3">
        <div
          class="w-9 h-9 rounded-lg bg-[var(--warning)]/15 text-[var(--warning)] flex items-center justify-center shrink-0"
        >
          <AppIcon name="alert-triangle" :size="18" />
        </div>
        <div class="min-w-0 space-y-2">
          <div class="text-[12.5px] font-mono text-[var(--text-primary)] break-all">
            {{ pendingExecAtt?.fileName }}
          </div>
          <p class="text-[13px] text-[var(--text-secondary)] leading-relaxed">
            {{ t("clipboard.execConfirmDesc") }}
          </p>
        </div>
      </div>
      <template #footer>
        <AppButton size="sm" @click="pendingExecAtt = null">
          {{ t("common.cancel") }}
        </AppButton>
        <AppButton size="sm" @click="confirmExecAttReveal">
          <AppIcon name="folder-open" :size="13" /> {{ t("clipboard.execConfirmReveal") }}
        </AppButton>
        <AppButton
          size="sm"
          class="!bg-[var(--warning)] !text-black !border-[var(--warning)] hover:opacity-90"
          @click="confirmExecAttRun"
        >
          {{ t("clipboard.execConfirmRun") }}
        </AppButton>
      </template>
    </AppModal>
  </div>
</template>
