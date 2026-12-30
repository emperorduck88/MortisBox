import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppSettings,
  AudioDeviceInfo,
  CaptureSessionPayload,
  ClipboardItem,
  ClipboardUrlPopupState,
  DisplayInfo,
  ExportMediaRequest,
  ExtensionStatus,
  LocalPathStatus,
  McpStatus,
  MediaFolder,
  MediaRecord,
  NoteAttachment,
  NoteItem,
  OcrResult,
  PlatformPermissions,
  ProbedMediaInfo,
  ProxyBodyPayload,
  ProxyExchangeDetail,
  ProxyExchangeSummary,
  ProxyFaultConfig,
  ProxyFilterConfig,
  ProxyLanDeviceInfo,
  ProxyLanPopupState,
  ProxyNavigatePayload,
  ProxyReplayRequest,
  ProxyRule,
  ProxyRuleGroup,
  ProxyStatus,
  QrDecodeResult,
  RecorderSettings,
  RecordingDraft,
  RecordingRegion,
  RecordingState,
  ReminderItem,
  RunningAppInfo,
  StartRecordingRequest,
  StorageInitStatus,
  StorageSummary,
  TempOrphanItem,
  UpdateStatus,
  WorkspaceNavTab,
} from "@/types/models";

export const isTauriEnv = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const isWindows = (): boolean =>
  typeof navigator !== "undefined" &&
  navigator.userAgent.toLowerCase().includes("windows");

/**
 * Convert a relative path inside MortisBoxData (or absolute path with `abs:` prefix)
 * into a streamable URL served by our custom Tauri `mortismedia` URI protocol
 * supporting full HTTP Range requests for video/audio scrubbing.
 */
export function toMediaUrl(relPath: string): string {
  if (!relPath) return "";
  if (
    relPath.startsWith("http://") ||
    relPath.startsWith("https://") ||
    relPath.startsWith("data:") ||
    relPath.startsWith("blob:")
  ) {
    return relPath;
  }
  const normalized = relPath.replace(/\\/g, "/").replace(/^\/+/, "");
  const encoded = normalized
    .split("/")
    .map((seg) => encodeURIComponent(seg))
    .join("/");
  if (isWindows()) {
    return `http://mortismedia.localhost/${encoded}`;
  }
  return `mortismedia://localhost/${encoded}`;
}

/**
 * Fallback handler for thumbnail `<img>` tags: if a cached thumbnail is missing,
 * fall back once to the original image path (or hide a missing video poster cover).
 */
export function fallbackToOriginalImage(ev: Event, originalRelPath?: string) {
  const img = ev.target as HTMLImageElement | null;
  if (!img) return;
  if (!originalRelPath) {
    img.style.display = "none";
    return;
  }
  if (img.dataset.fallbackApplied === "1") return;
  const fallbackUrl = toMediaUrl(originalRelPath);
  if (fallbackUrl && img.src !== fallbackUrl) {
    img.dataset.fallbackApplied = "1";
    img.src = fallbackUrl;
  }
}

export async function safeInvoke<T>(
  cmd: string,
  args?: Record<string, unknown>
): Promise<T> {
  if (!isTauriEnv()) {
    throw new Error(`Not running inside Tauri runtime (command: ${cmd})`);
  }
  return invoke<T>(cmd, args);
}

export async function safeListen<T>(
  event: string,
  handler: (payload: T) => void
): Promise<UnlistenFn> {
  if (!isTauriEnv()) {
    return () => {};
  }
  return listen<T>(event, (ev) => handler(ev.payload));
}

export interface ScrollProgress {
  width: number;
  height: number;
  viewportTop: number | null;
  viewportHeight: number;
  status: "ready" | "lost" | "limit";
  preview: string | null;
}

export const api = {
  // Storage & Bootstrap
  getStorageInitStatus: () =>
    safeInvoke<StorageInitStatus>("get_storage_init_status"),
  setDataRoot: (newRoot: string, migrateExisting: boolean) =>
    safeInvoke<StorageInitStatus>("set_data_root", {
      newRoot,
      migrateExisting,
    }),
  getStorageSummary: () => safeInvoke<StorageSummary>("get_storage_summary"),
  openFolderInExplorer: (absPath: string) =>
    safeInvoke<void>("open_folder_in_explorer", { absPath }),
  inspectLocalPaths: (paths: string[]) =>
    safeInvoke<LocalPathStatus[]>("inspect_local_paths", { paths }),
  openLocalPath: (path: string) =>
    safeInvoke<void>("open_local_path", { path }),
  saveMediaFileToPath: (relPath: string, destPath: string) =>
    safeInvoke<void>("save_media_file_to_path", { relPath, destPath }),
  cleanFolder: (folderKey: string) =>
    safeInvoke<number>("clean_folder", { folderKey }),
  listTempOrphans: () => safeInvoke<TempOrphanItem[]>("list_temp_orphans"),
  discardTempFile: (relPath: string) =>
    safeInvoke<void>("discard_temp_file", { relPath }),

  // Settings & Hotkeys & Permissions
  getSettings: () => safeInvoke<AppSettings>("get_settings"),
  saveSettings: (settings: AppSettings) =>
    safeInvoke<AppSettings>("save_settings", { settings }),
  saveRecorderSettings: (recorder: RecorderSettings) =>
    safeInvoke<void>("save_recorder_settings", { recorder }),
  saveWorkspaceOrder: (workspaceOrder: WorkspaceNavTab[]) =>
    safeInvoke<WorkspaceNavTab[]>("save_workspace_order", { workspaceOrder }),
  resetDefaultHotkeys: () =>
    safeInvoke<AppSettings>("reset_default_hotkeys"),
  toggleScrollReverse: (enabled?: boolean) =>
    safeInvoke<boolean>("toggle_scroll_reverse", { enabled: enabled ?? null }),
  setHotkeysSuspended: (suspended: boolean) =>
    safeInvoke<void>("set_hotkeys_suspended", { suspended }),
  getPermissions: () => safeInvoke<PlatformPermissions>("get_permissions"),
  openPermissionSettings: (permissionKey: string) =>
    safeInvoke<void>("open_permission_settings", { permissionKey }),
  setWindowAlwaysOnTop: (alwaysOnTop: boolean) =>
    safeInvoke<void>("set_window_always_on_top", { alwaysOnTop }),
  toggleDeskpinPicker: (hideMain = false) =>
    safeInvoke<boolean>("toggle_deskpin_picker", { hideMain }),

  // Clipboard
  listClipboardItems: (query = "", kind = "all", preview = false) =>
    safeInvoke<ClipboardItem[]>("list_clipboard_items", { query, kind, preview }),
  copyClipboardItem: (id: string) =>
    safeInvoke<void>("copy_clipboard_item", { id }),
  togglePinClipboardItem: (id: string) =>
    safeInvoke<boolean>("toggle_pin_clipboard_item", { id }),
  deleteClipboardItem: (id: string) =>
    safeInvoke<void>("delete_clipboard_item", { id }),
  clearClipboardHistory: () => safeInvoke<void>("clear_clipboard_history"),
  clipboardItemToNote: (id: string) =>
    safeInvoke<NoteItem>("clipboard_item_to_note", { id }),
  getClipboardUrlPopupState: () =>
    safeInvoke<ClipboardUrlPopupState | null>("get_clipboard_url_popup_state"),
  openUrlInBrowser: (url: string) =>
    safeInvoke<void>("open_url_in_browser", { url }),
  openClipboardPopupUrl: (url: string) =>
    safeInvoke<void>("open_clipboard_popup_url", { url }),
  presentClipboardUrlPopup: () =>
    safeInvoke<void>("present_clipboard_url_popup"),
  dismissClipboardUrlPopup: () =>
    safeInvoke<void>("dismiss_clipboard_url_popup"),
  closeClipboardHistoryPopup: () =>
    safeInvoke<void>("close_clipboard_history_popup"),
  presentClipboardHistoryPopup: () =>
    safeInvoke<void>("present_clipboard_history_popup"),

  // Notes (Auto-save permanent storage)
  listNotes: (query?: string, tag?: string, includeTrash?: boolean) =>
    safeInvoke<NoteItem[]>("list_notes", {
      query: query ?? "",
      tag: tag ?? "",
      includeTrash: includeTrash ?? false,
    }),
  upsertNote: (payload: {
    id?: string;
    title: string;
    content: string;
    tags: string[];
    isPinned: boolean;
  }) => safeInvoke<NoteItem>("upsert_note", { payload }),
  addNoteAttachmentFromPath: (noteId: string, sourcePath: string) =>
    safeInvoke<NoteAttachment>("add_note_attachment_from_path", {
      noteId,
      sourcePath,
    }),
  addNoteAttachmentFromBytes: (
    noteId: string,
    fileName: string,
    mimeType: string,
    bytesBase64: string
  ) =>
    safeInvoke<NoteAttachment>("add_note_attachment_from_bytes", {
      noteId,
      fileName,
      mimeType,
      bytesBase64,
    }),
  deleteNoteAttachment: (attachmentId: string) =>
    safeInvoke<void>("delete_note_attachment", { attachmentId }),
  softDeleteNote: (id: string) => safeInvoke<void>("soft_delete_note", { id }),
  restoreNote: (id: string) => safeInvoke<void>("restore_note", { id }),
  permanentDeleteNote: (id: string) =>
    safeInvoke<void>("permanent_delete_note", { id }),
  emptyNoteTrash: () => safeInvoke<number>("empty_note_trash"),

  // Reminders
  listReminders: (status?: string) =>
    safeInvoke<ReminderItem[]>("list_reminders", { status: status ?? "all" }),
  upsertReminder: (payload: {
    id?: string;
    title: string;
    description?: string;
    noteId?: string | null;
    triggerAt: number;
    repeatRule: string;
    intervalMinutes: number;
  }) => safeInvoke<ReminderItem>("upsert_reminder", { payload }),
  snoozeReminder: (id: string, minutes: number) =>
    safeInvoke<ReminderItem>("snooze_reminder", { id, minutes }),
  completeReminder: (id: string) =>
    safeInvoke<ReminderItem>("complete_reminder", { id }),
  deleteReminder: (id: string) => safeInvoke<void>("delete_reminder", { id }),

  // Screenshot, Pin, Native OCR
  startScrollCapture: (sessionId: string, region: RecordingRegion) =>
    safeInvoke<void>("start_scroll_capture", { sessionId, region }),
  pollScrollCapture: () => safeInvoke<ScrollProgress | null>("poll_scroll_capture"),
  copyScrollCapture: () => safeInvoke<void>("copy_scroll_capture"),
  editScrollCapture: () => safeInvoke<void>("edit_scroll_capture"),
  takeScrollCapturePng: () => safeInvoke<ArrayBuffer>("take_scroll_capture_png"),
  startScreenshotCapture: () =>
    safeInvoke<CaptureSessionPayload>("start_screenshot_capture"),
  getCaptureSession: (sessionId: string) =>
    safeInvoke<CaptureSessionPayload>("get_capture_session", { sessionId }),
  getActiveCaptureSession: () =>
    safeInvoke<CaptureSessionPayload | null>("get_active_capture_session"),
  saveScreenshotCrop: (payload: {
    sessionId: string;
    pngBase64: string;
    width: number;
    height: number;
    action: "copy" | "save" | "pin" | "note";
    pinX?: number;
    pinY?: number;
    logicalWidth?: number;
    logicalHeight?: number;
    pinPhysicalX?: number;
    pinPhysicalY?: number;
  }) => safeInvoke<MediaRecord | null>("save_screenshot_crop", { payload }),
  saveImageToLibrary: (
    pngBase64: string,
    width: number,
    height: number,
    copyToClipboard = false,
    folderId?: string | null,
    sourceKey?: string | null,
    title?: string | null
  ) =>
    safeInvoke<MediaRecord>("save_image_to_library", {
      pngBase64,
      width,
      height,
      copyToClipboard,
      folderId: folderId ?? null,
      sourceKey: sourceKey ?? null,
      title: title ?? null,
    }),
  saveImageFileToLibrary: (
    relPath: string,
    folderId?: string | null,
    sourceKey?: string | null,
    title?: string | null
  ) =>
    safeInvoke<MediaRecord>("save_image_file_to_library", {
      relPath,
      folderId: folderId ?? null,
      sourceKey: sourceKey ?? null,
      title: title ?? null,
    }),
  hasMediaSourceSaved: (sourceKey: string) =>
    safeInvoke<boolean>("has_media_source_saved", { sourceKey }),
  overwriteImageRecord: (payload: {
    sourceKind: "clipboard" | "media" | "noteAttachment";
    sourceId: string;
    pngBase64: string;
    width: number;
    height: number;
  }) => safeInvoke<void>("overwrite_image_record", payload),
  runNativeOcrOnBase64: (pngBase64: string) =>
    safeInvoke<OcrResult>("run_native_ocr_on_base64", { pngBase64 }),
  runNativeOcrOnFile: (relPath: string) =>
    safeInvoke<OcrResult>("run_native_ocr_on_file", { relPath }),
  decodeQrFromBase64: (pngBase64: string) =>
    safeInvoke<QrDecodeResult>("decode_qr_from_base64", { pngBase64 }),
  decodeQrFromFile: (relPath: string) =>
    safeInvoke<QrDecodeResult>("decode_qr_from_file", { relPath }),
  openPinFromFile: (relPath: string, width?: number, height?: number) =>
    safeInvoke<void>("open_pin_from_file", {
      relPath,
      width: width ?? null,
      height: height ?? null,
    }),
  openPinFromBase64: (pngBase64: string, width?: number, height?: number) =>
    safeInvoke<void>("open_pin_from_base64", {
      pngBase64,
      width: width ?? null,
      height: height ?? null,
    }),
  openPinFromText: (text: string) =>
    safeInvoke<void>("open_pin_from_text", { text }),
  getPinText: (textKey: string) =>
    safeInvoke<string | null>("get_pin_text", { textKey }),
  copyImageBase64ToClipboard: (pngBase64: string) =>
    safeInvoke<void>("copy_image_base64_to_clipboard", { pngBase64 }),
  saveImageBase64ToPath: (pngBase64: string, destPath: string) =>
    safeInvoke<void>("save_image_base64_to_path", { pngBase64, destPath }),
  closePinWindow: (relPath: string, textKey?: string) =>
    safeInvoke<void>("close_pin_window", { relPath, textKey: textKey ?? null }),
  openNoteInMainWindow: (noteId: string) =>
    safeInvoke<void>("open_note_in_main_window", { noteId }),
  closeCaptureSession: (sessionId: string) =>
    safeInvoke<void>("close_capture_session", { sessionId }),
  pickRecordingRegion: (displayId?: string) =>
    safeInvoke<CaptureSessionPayload>("pick_recording_region", {
      displayId: displayId ?? null,
    }),
  confirmRecordingRegion: (sessionId: string, region: RecordingRegion) =>
    safeInvoke<void>("confirm_recording_region", { sessionId, region }),

  // Recording (Screen & Audio) + Trim & Image Overlay Export
  listDisplays: () => safeInvoke<DisplayInfo[]>("list_displays"),
  listAudioDevices: () => safeInvoke<AudioDeviceInfo[]>("list_audio_devices"),
  openRecorderBar: (mode: "screen" | "audio") =>
    safeInvoke<void>("open_recorder_bar", { mode }),
  setRegionRecorderBarCompact: (compact: boolean) =>
    safeInvoke<void>("set_region_recorder_bar_compact", { compact }),
  getRecordingState: () => safeInvoke<RecordingState>("get_recording_state"),
  startRecording: (request: StartRecordingRequest) =>
    safeInvoke<RecordingState>("start_recording", { request }),
  pauseRecording: () => safeInvoke<RecordingState>("pause_recording"),
  resumeRecording: () => safeInvoke<RecordingState>("resume_recording"),
  stopRecording: () => safeInvoke<RecordingDraft>("stop_recording"),
  cancelRecording: () => safeInvoke<void>("cancel_recording"),
  getRecordingDraft: (sessionId: string) =>
    safeInvoke<RecordingDraft>("get_recording_draft", { sessionId }),
  openMediaEditor: (draft: RecordingDraft) =>
    safeInvoke<void>("open_media_editor", { draft }),
  importLocalMediaForEditor: (sourcePath: string, targetFolderId?: string | null) =>
    safeInvoke<RecordingDraft>("import_local_media_for_editor", {
      sourcePath,
      targetFolderId: targetFolderId ?? null,
    }),
  stageEditorTrackMedia: (sourcePath: string) =>
    safeInvoke<ProbedMediaInfo>("stage_editor_track_media", { sourcePath }),
  releaseExternalMediaTokens: (tokens: string[]) =>
    safeInvoke<void>("release_external_media_tokens", { tokens }),
  stageOverlayImage: (sourcePath: string) =>
    safeInvoke<{ relPath: string; width: number; height: number }>(
      "stage_overlay_image",
      { sourcePath }
    ),
  stageOverlayPngBase64: (pngBase64: string) =>
    safeInvoke<string>("stage_overlay_png_base64", { pngBase64 }),
  exportRecordedMedia: (request: ExportMediaRequest) =>
    safeInvoke<MediaRecord>("export_recorded_media", { request }),
  finishRecordingEditor: (
    sessionId: string,
    tempRelPath: string,
    extraTempPaths?: string[]
  ) =>
    safeInvoke<void>("finish_recording_editor", {
      sessionId,
      tempRelPath,
      extraTempPaths: extraTempPaths ?? null,
    }),

  // Media Library & ASR (Offline Speech-to-Text)
  listMediaRecords: (kind?: string, query?: string) =>
    safeInvoke<MediaRecord[]>("list_media_records", {
      kind: kind ?? "all",
      query: query ?? "",
    }),
  renameMediaRecord: (id: string, title: string) =>
    safeInvoke<MediaRecord>("rename_media_record", { id, title }),
  deleteMediaRecord: (id: string) =>
    safeInvoke<void>("delete_media_record", { id }),
  listMediaFolders: () => safeInvoke<MediaFolder[]>("list_media_folders"),
  createMediaFolder: (name: string) =>
    safeInvoke<MediaFolder>("create_media_folder", { name }),
  renameMediaFolder: (id: string, name: string) =>
    safeInvoke<MediaFolder>("rename_media_folder", { id, name }),
  togglePinMediaFolder: (id: string) =>
    safeInvoke<MediaFolder>("toggle_pin_media_folder", { id }),
  reorderMediaFolders: (orderedIds: string[]) =>
    safeInvoke<MediaFolder[]>("reorder_media_folders", { orderedIds }),
  deleteMediaFolder: (id: string) =>
    safeInvoke<number>("delete_media_folder", { id }),
  moveMediaRecordsToFolder: (ids: string[], folderId?: string | null) =>
    safeInvoke<number>("move_media_records_to_folder", {
      ids,
      folderId: folderId ?? null,
    }),
  listExtensions: () => safeInvoke<ExtensionStatus[]>("list_extensions"),
  downloadExtension: (extensionId: "ffmpeg" | "asr_sensevoice") =>
    safeInvoke<ExtensionStatus>("download_extension", { extensionId }),
  uninstallExtension: (extensionId: "ffmpeg" | "asr_sensevoice") =>
    safeInvoke<void>("uninstall_extension", { extensionId }),
  transcribeMediaRecord: (mediaId: string) =>
    safeInvoke<MediaRecord>("transcribe_media_record", { mediaId }),
  transcriptToNote: (mediaId: string) =>
    safeInvoke<NoteItem>("transcript_to_note", { mediaId }),

  // App Updates
  getUpdateStatus: () => safeInvoke<UpdateStatus>("get_update_status"),
  dismissUpdateBadge: () => safeInvoke<UpdateStatus>("dismiss_update_badge"),
  checkForUpdates: (silent = false) =>
    safeInvoke<UpdateStatus>("check_for_updates", { silent }),
  installLatestUpdate: () => safeInvoke<void>("install_latest_update"),

  // Network Proxy & MITM
  proxyGetStatus: () => safeInvoke<ProxyStatus>("proxy_get_status"),
  proxyStart: (opts?: {
    port?: number;
    allowLan?: boolean;
    enableSystemProxy?: boolean;
  }) =>
    safeInvoke<ProxyStatus>("proxy_start", {
      port: opts?.port ?? null,
      allowLan: opts?.allowLan ?? null,
      enableSystemProxy: opts?.enableSystemProxy ?? null,
    }),
  proxyStop: () => safeInvoke<ProxyStatus>("proxy_stop"),
  proxyToggleSystemProxy: (enabled: boolean) =>
    safeInvoke<ProxyStatus>("proxy_toggle_system_proxy", { enabled }),
  proxyEmergencyRestoreSystemProxy: () =>
    safeInvoke<ProxyStatus>("proxy_emergency_restore_system_proxy"),
  proxySetPaused: (paused: boolean) =>
    safeInvoke<ProxyStatus>("proxy_set_paused", { paused }),
  proxyListExchanges: () =>
    safeInvoke<ProxyExchangeSummary[]>("proxy_list_exchanges"),
  proxySearchExchanges: (query: string) =>
    safeInvoke<string[]>("proxy_search_exchanges", { query }),
  proxyGetExchangeDetail: (id: string) =>
    safeInvoke<ProxyExchangeDetail>("proxy_get_exchange_detail", { id }),
  proxyLoadBody: (id: string, side: "request" | "response", full = false) =>
    safeInvoke<ProxyBodyPayload>("proxy_load_body", { id, side, full }),
  proxySaveBodyToFile: (
    id: string,
    side: "request" | "response",
    targetPath: string
  ) => safeInvoke<number>("proxy_save_body_to_file", { id, side, targetPath }),
  proxyClearExchanges: () => safeInvoke<ProxyStatus>("proxy_clear_exchanges"),
  proxyReplayRequest: (request: ProxyReplayRequest) =>
    safeInvoke<ProxyExchangeSummary>("proxy_replay_request", { request }),
  proxyExchangeToNote: (id: string) =>
    safeInvoke<NoteItem>("proxy_exchange_to_note", { id }),
  proxyInstallCa: () => safeInvoke<ProxyStatus>("proxy_install_ca"),
  proxyResetCa: () => safeInvoke<ProxyStatus>("proxy_reset_ca"),
  proxyListRuleGroups: () =>
    safeInvoke<ProxyRuleGroup[]>("proxy_list_rule_groups"),
  proxyUpsertRuleGroup: (group: ProxyRuleGroup) =>
    safeInvoke<ProxyRuleGroup>("proxy_upsert_rule_group", { group }),
  proxyDeleteRuleGroup: (id: string) =>
    safeInvoke<void>("proxy_delete_rule_group", { id }),
  proxyListRules: (groupId?: string) =>
    safeInvoke<ProxyRule[]>("proxy_list_rules", { groupId: groupId ?? null }),
  proxyUpsertRule: (rule: ProxyRule) =>
    safeInvoke<ProxyRule>("proxy_upsert_rule", { rule }),
  proxyDeleteRule: (id: string) =>
    safeInvoke<void>("proxy_delete_rule", { id }),
  proxyGetFilterConfig: () =>
    safeInvoke<ProxyFilterConfig>("proxy_get_filter_config"),
  proxySaveFilterConfig: (config: ProxyFilterConfig) =>
    safeInvoke<ProxyFilterConfig>("proxy_save_filter_config", { config }),
  proxyGetFaultConfig: () =>
    safeInvoke<ProxyFaultConfig>("proxy_get_fault_config"),
  proxySaveFaultConfig: (config: ProxyFaultConfig) =>
    safeInvoke<ProxyFaultConfig>("proxy_save_fault_config", { config }),
  proxyListRunningApps: () =>
    safeInvoke<RunningAppInfo[]>("proxy_list_running_apps"),
  proxyGetLanPopupState: () =>
    safeInvoke<ProxyLanPopupState | null>("proxy_get_lan_popup_state"),
  proxyPresentLanPopup: () =>
    safeInvoke<void>("proxy_present_lan_popup"),
  proxyDismissLanPopup: () =>
    safeInvoke<void>("proxy_dismiss_lan_popup"),
  proxyLanPopupOnlyDevices: (ips: string[]) =>
    safeInvoke<ProxyFilterConfig>("proxy_lan_popup_only_devices", { ips }),
  proxyLanPopupOpenFilters: (ips: string[]) =>
    safeInvoke<void>("proxy_lan_popup_open_filters", { ips }),
  proxyListLanDevices: () =>
    safeInvoke<ProxyLanDeviceInfo[]>("proxy_list_lan_devices"),
  proxyTakePendingNav: () =>
    safeInvoke<ProxyNavigatePayload | null>("proxy_take_pending_nav"),

  // Local MCP Server
  mcpGetStatus: () => safeInvoke<McpStatus>("mcp_get_status"),
  mcpRegenerateToken: () => safeInvoke<AppSettings>("mcp_regenerate_token"),
};
