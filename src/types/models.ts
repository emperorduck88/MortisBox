export type ThemeMode = "dark" | "light" | "mint" | "system";
export type LanguageMode = "zh" | "en";
export type BuiltinRingtone = "crystal" | "marimba" | "pulse" | "zen" | "custom";
export type WorkspaceNavTab =
  | "clipboard"
  | "notes"
  | "reminders"
  | "media"
  | "qrcode"
  | "proxy";

export interface ModuleSwitches {
  screenshot: boolean;
  screenRecorder: boolean;
  audioRecorder: boolean;
  clipboard: boolean;
  notes: boolean;
  reminders: boolean;
  qrcode: boolean;
  scrollReverse: boolean;
  proxy: boolean;
}

export interface HotkeySettings {
  /** Default: "F1" for screenshot, "F2" for recording, "F3" for main window, "F4" for DeskPin (Windows), "Ctrl+O" for opening first clipboard URL, "Ctrl+Q" for quick QR code */
  screenshot: string;
  toggleMainWindow: string;
  toggleScreenRecord: string;
  deskpin: string;
  toggleAudioRecord: string;
  toggleScrollReverse: string;
  togglePinsVisibility: string;
  quickNote: string;
  openClipboard: string;
  openClipboardUrl: string;
  openQrcode: string;
  toggleProxy: string;
  paused: boolean;
}

export interface ClipboardSettings {
  maxItems: number; // 1..=200
  paused: boolean;
  maxImageMb: number;
  ignoredApps: string[];
  urlPopupEnabled: boolean;
  urlHotkeyEnabled: boolean;
}

export interface ClipboardUrlPopupState {
  url: string;
  hotkey: string;
  durationMs: number;
  seq: number;
}

export interface RecorderSettings {
  defaultResolution: "native" | "4k" | "2k" | "1080p" | "720p" | "480p" | "360p";
  defaultFps: number;
  recordSystemAudio: boolean;
  recordMicAudio: boolean;
  micDeviceId: string;
  audioFormat: "m4a" | "mp3" | "wav";
}

export interface ScrollReverseSettings {
  enabled: boolean;
  reverseHorizontal: boolean;
  mouseOnly: boolean;
}

export interface ReminderSettings {
  ringtone: BuiltinRingtone;
  customRingtonePath: string;
  soundEnabled: boolean;
}

export type ProxyUpstreamMode = "auto" | "direct" | "custom";

export interface ProxySettings {
  port: number;
  allowLan: boolean;
  decryptHttps: boolean;
  autoSystemProxy: boolean;
  maxItems: number;
  memoryBodyBudgetMb: number;
  inlineBodyLimitKb: number;
  diskBodyLimitMb: number;
  diskQuotaMb: number;
  upstreamMode: ProxyUpstreamMode;
  customUpstream: string;
  showProcessName: boolean;
  lanDevicePopupEnabled: boolean;
}

export interface McpToolGroups {
  proxy: boolean;
  media: boolean;
  reminders: boolean;
  notes: boolean;
  clipboard: boolean;
}

export interface McpSettings {
  enabled: boolean;
  port: number;
  token: string;
  maskSensitiveHeaders: boolean;
  toolGroups: McpToolGroups;
}

export interface McpStatus {
  running: boolean;
  port: number;
  endpointUrl: string;
  lastError: string | null;
}

export interface AppSettings {
  defaultsResetAt?: number;
  theme: ThemeMode;
  language: LanguageMode;
  launchAtStartup: boolean;
  silentStartup: boolean;
  closeToTray: boolean;
  alwaysOnTop: boolean;
  includePrerelease: boolean;
  autoSilentUpdate: boolean;
  modules: ModuleSwitches;
  workspaceOrder: WorkspaceNavTab[];
  hotkeys: HotkeySettings;
  clipboard: ClipboardSettings;
  recorder: RecorderSettings;
  scrollReverse: ScrollReverseSettings;
  reminders: ReminderSettings;
  proxy: ProxySettings;
  mcp: McpSettings;
}

export interface StorageInitStatus {
  dataRoot: string;
  isPortable: boolean;
  needsUserSelection: boolean;
  exeDirWritable: boolean;
  suggestedFallbackRoot: string;
}

export interface FolderUsage {
  key: string;
  label: string;
  relPath: string;
  absPath: string;
  bytes: number;
  fileCount: number;
  cleanable: boolean;
}

export interface StorageSummary {
  dataRoot: string;
  isPortable: boolean;
  totalBytes: number;
  folders: FolderUsage[];
}

export interface TempOrphanItem {
  id: string;
  kind: "recording" | "audio";
  relPath: string;
  absPath: string;
  byteSize: number;
  createdAt: number;
  durationMs: number;
  width: number;
  height: number;
  fps: number;
}

export type ClipboardKind = "text" | "image" | "files";

export interface ClipboardItem {
  id: string;
  kind: ClipboardKind;
  contentText: string;
  fileRelPath: string;
  thumbRelPath: string;
  byteSize: number;
  isPinned: boolean;
  sourceApp: string;
  createdAt: number;
  detectedUrl?: string | null;
}

export type AttachmentKind = "image" | "audio" | "video" | "file";

export interface LocalPathStatus {
  path: string;
  exists: boolean;
  isDir: boolean;
  byteSize: number;
}

export interface NoteAttachment {
  id: string;
  noteId: string;
  kind: AttachmentKind;
  fileName: string;
  relPath: string;
  thumbRelPath: string;
  byteSize: number;
  durationMs: number;
  createdAt: number;
}

export interface NoteItem {
  id: string;
  title: string;
  content: string;
  tags: string[];
  isPinned: boolean;
  isDeleted: boolean;
  deletedAt: number | null;
  attachments: NoteAttachment[];
  createdAt: number;
  updatedAt: number;
}

export type RepeatRule =
  | "none"
  | "daily"
  | "workday"
  | "weekly"
  | "monthly"
  | "interval";

export interface ReminderItem {
  id: string;
  title: string;
  description: string;
  noteId: string | null;
  triggerAt: number; // unix ms
  repeatRule: RepeatRule;
  intervalMinutes: number;
  status: "pending" | "snoozed" | "done";
  createdAt: number;
}

export type MediaRecordKind = "screenshot" | "recording" | "audio";

export interface MediaFolder {
  id: string;
  name: string;
  isPinned: boolean;
  sortOrder: number;
  createdAt: number;
  updatedAt: number;
}

export interface MediaRecord {
  id: string;
  kind: MediaRecordKind;
  title: string;
  relPath: string;
  thumbRelPath: string;
  width: number;
  height: number;
  fps: number;
  durationMs: number;
  byteSize: number;
  transcriptText: string;
  folderId?: string | null;
  createdAt: number;
}

export interface DisplayInfo {
  id: string;
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
  scaleFactor: number;
  refreshRateHz: number;
  isPrimary: boolean;
}

export interface AudioDeviceInfo {
  id: string;
  name: string;
  isDefault: boolean;
}

export interface CaptureWindowRect {
  x: number;
  y: number;
  width: number;
  height: number;
  title?: string;
}

export interface CaptureSessionPayload {
  sessionId: string;
  tempRelPath: string;
  width: number;
  height: number;
  scaleFactor: number;
  displayX: number;
  displayY: number;
  mode?: "screenshot" | "region";
  windows?: CaptureWindowRect[];
  cursorX?: number | null;
  cursorY?: number | null;
}

export interface OcrResult {
  text: string;
  engine: string;
  languageHint?: string;
}

export interface QrDecodeResult {
  text: string;
  texts: string[];
  url?: string | null;
}

export interface RecordingRegion {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface StartRecordingRequest {
  mode: "screen" | "audio";
  displayId?: string;
  region?: RecordingRegion | null;
  resolution: "native" | "4k" | "2k" | "1080p" | "720p" | "480p" | "360p";
  fps: number;
  recordSystemAudio: boolean;
  recordMicAudio: boolean;
  micDeviceId?: string;
  audioFormat?: "m4a" | "mp3" | "wav";
}

export interface RecordingState {
  active: boolean;
  paused: boolean;
  mode: "screen" | "audio" | null;
  sessionId: string | null;
  region: RecordingRegion | null;
  elapsedMs: number;
  rmsLevel: number; // 0.0..=1.0
  width: number;
  height: number;
  fps: number;
}

export interface RecordingDraft {
  sessionId: string;
  mode: "screen" | "audio";
  tempRelPath: string;
  byteSize: number;
  durationMs: number;
  width: number;
  height: number;
  fps: number;
  hasAudio: boolean;
  targetFolderId?: string | null;
  title?: string | null;
}

/** Overlay inserted into a video for a time range (image, solid color block, or text layer) */
export interface VideoImageOverlay {
  id: string;
  imagePath: string; // absolute or data-relative path (empty for unsaved color/text overlays until export)
  previewUrl?: string;
  /** Normalized coordinates (0.0..=1.0) relative to video width/height */
  xRatio: number;
  yRatio: number;
  wRatio: number;
  hRatio: number;
  startSec: number;
  endSec: number;
  opacity: number; // 0.1..=1.0
  // Frontend-only metadata for solid color blocks & text layers (rendered to PNG on export)
  kind?: "image" | "color" | "text";
  color?: string;
  text?: string;
  fontFamily?: string;
  fontSize?: number; // px relative to 720p output height
  fontWeight?: "normal" | "bold";
  textAlign?: "left" | "center" | "right";
  bgEnabled?: boolean;
  bgColor?: string;
  bgOpacity?: number;
}

export interface VideoTrackClip {
  id: string;
  sourcePath: string;
  title: string;
  sourceDurationSec: number;
  trimInSec: number;
  startSec: number;
  endSec: number;
  xRatio: number;
  yRatio: number;
  wRatio: number;
  hRatio: number;
  opacity: number;
  volume: number;
  muted: boolean;
  hasAudio: boolean;
  audioDetached: boolean;
}

export interface AudioTrackClip {
  id: string;
  sourcePath: string;
  title: string;
  sourceDurationSec: number;
  trimInSec: number;
  startSec: number;
  endSec: number;
  volume: number;
  muted: boolean;
}

export interface ProbedMediaInfo {
  relPath: string;
  title: string;
  mode: "screen" | "audio";
  byteSize: number;
  durationMs: number;
  width: number;
  height: number;
  fps: number;
  hasAudio: boolean;
}

export interface ExportMediaRequest {
  sessionId: string;
  mode: "screen" | "audio";
  tempRelPath: string;
  format: "mp4" | "gif" | "m4a" | "mp3" | "wav";
  targetWidth?: number | null;
  targetHeight?: number | null;
  targetFps?: number | null;
  quality: "high" | "medium" | "compact";
  trimStartSec: number;
  trimEndSec: number;
  mainOffsetSec?: number;
  mainTrimInSec?: number;
  mainDurationSec?: number;
  overlays: VideoImageOverlay[];
  videoTracks?: VideoTrackClip[];
  audioTracks?: AudioTrackClip[];
  mainAudioMuted?: boolean;
  mainAudioVolume?: number;
  title?: string;
  fastNativeSave: boolean;
  folderId?: string | null;
  destPath?: string | null;
}

export interface ExportProgressEvent {
  sessionId: string;
  percent: number;
  stage: string;
}

export interface ExtensionStatus {
  id: "ffmpeg" | "asr_sensevoice";
  name: string;
  installed: boolean;
  path: string;
  byteSize: number;
  description: string;
  estimatedDownloadMb: number;
}

export interface PermissionItem {
  key: string;
  label: string;
  granted: boolean;
  requiredFor: string;
  hint: string;
}

export interface PlatformPermissions {
  platform: "windows" | "macos" | "linux";
  items: PermissionItem[];
}

export type UpdateStage =
  | "idle"
  | "checking"
  | "available"
  | "up_to_date"
  | "downloading"
  | "extracting"
  | "installing"
  | "building"
  | "error";

export interface UpdateStatus {
  currentVersion: string;
  latestVersion: string | null;
  latestTag: string | null;
  buildingVersion?: string | null;
  hasUpdate: boolean;
  badgeVisible: boolean;
  checking: boolean;
  updating: boolean;
  downloadPercent: number;
  downloadedBytes?: number;
  totalBytes?: number | null;
  downloadSpeedBps?: number;
  stage: UpdateStage;
  errorMessage: string | null;
  releaseUrl: string;
  downloadUrl: string | null;
  installKind: "windows_portable" | "windows_installer" | "macos_app" | "unsupported";
  lastCheckedAt: number | null;
}

// ==================== Network Proxy & MITM ====================

export type ProxyBodyState = "empty" | "inline" | "spilled" | "omitted" | "evicted";

export interface ProxyStatus {
  running: boolean;
  paused: boolean;
  port: number;
  allowLan: boolean;
  decryptHttps: boolean;
  lanIp: string | null;
  certDownloadUrl: string | null;
  systemProxyEnabled: boolean;
  caExists: boolean;
  caTrusted: boolean;
  caFingerprint: string;
  caCertPath: string;
  upstreamEffective: string | null;
  capturedCount: number;
  memBodyBytes: number;
  diskBodyBytes: number;
  activeRuleCount: number;
  hasSysproxyBackup: boolean;
}

export interface ProxyHeaderEntry {
  name: string;
  value: string;
}

export interface ProxyExchangeSummary {
  id: string;
  seq: number;
  startedAt: number;
  durationMs: number;
  method: string;
  scheme: string;
  host: string;
  path: string;
  url: string;
  status: number;
  contentType: string;
  reqSize: number;
  resSize: number;
  clientApp: string;
  clientIp: string;
  isHttps: boolean;
  matchedRules: string[];
  rewrittenUrl: string | null;
  hasRewrite: boolean;
  isMocked: boolean;
  error: string | null;
  reqBodyState: ProxyBodyState;
  resBodyState: ProxyBodyState;
  injectedFault?: string | null;
  addedDelayMs?: number;
}

export interface ProxyRewriteDiff {
  originalUrl: string;
  rewrittenUrl: string;
  originalReqHeaders: ProxyHeaderEntry[];
  rewrittenReqHeaders: ProxyHeaderEntry[];
  originalResHeaders: ProxyHeaderEntry[];
  rewrittenResHeaders: ProxyHeaderEntry[];
  matchedRules: string[];
  isMocked: boolean;
}

export interface ProxyBodyPayload {
  state: ProxyBodyState;
  totalBytes: number;
  loadedBytes: number;
  truncated: boolean;
  isBinary: boolean;
  isImage: boolean;
  contentType: string;
  text: string | null;
  base64: string | null;
  spillExpired: boolean;
}

export interface ProxyExchangeDetail {
  summary: ProxyExchangeSummary;
  reqHeaders: ProxyHeaderEntry[];
  resHeaders: ProxyHeaderEntry[];
  reqBody: ProxyBodyPayload;
  resBody: ProxyBodyPayload;
  diff: ProxyRewriteDiff | null;
  curlCommand: string;
}

export interface ProxyRuleGroup {
  id: string;
  name: string;
  enabled: boolean;
  sortOrder: number;
  createdAt: number;
  updatedAt: number;
}

export interface ProxyHeaderOp {
  target: "request" | "response";
  action: "set" | "append" | "remove";
  name: string;
  value: string;
}

export type ProxyRuleKind = "map_remote" | "header" | "mock" | "map_local" | "fault";
export type ProxyMatchType = "wildcard" | "regex" | "contains";
export type ProxyFaultMode = "status" | "timeout" | "reset";

export interface ProxyRuleFault {
  enabled: boolean;
  delaySec: number;
  errorEnabled: boolean;
  errorRatePct: number;
  errorMode: ProxyFaultMode;
  errorStatus: number;
  errorBody: string;
  timeoutSec: number;
}

export interface ProxyFaultConfig {
  enabled: boolean;
  delaySec: number;
  errorEnabled: boolean;
  errorRatePct: number;
  errorMode: ProxyFaultMode;
  errorStatus: number;
  errorBody: string;
  timeoutSec: number;
  bypassLocalhost: boolean;
  bypassOptions: boolean;
  applyToMock: boolean;
}

export interface ProxyRule {
  id: string;
  groupId: string;
  name: string;
  enabled: boolean;
  sortOrder: number;
  matchPattern: string;
  matchType: ProxyMatchType;
  methods: string[];
  ruleKind: ProxyRuleKind;
  mapRemoteUrl: string;
  rewriteHost: boolean;
  rewriteCookie: boolean;
  autoCors: boolean;
  skipTlsVerify: boolean;
  headerOps: ProxyHeaderOp[];
  mockStatus: number;
  mockContentType: string;
  mockBody: string;
  mapLocalPath: string;
  fault?: ProxyRuleFault | null;
  createdAt: number;
  updatedAt: number;
}

export type ProxyListMode = "all" | "whitelist" | "blacklist";

export interface ProxyFilterConfig {
  appMode: ProxyListMode;
  appList: string[];
  urlMode: ProxyListMode;
  urlList: string[];
  builtinPassthroughEnabled: boolean;
  rulesOverrideFilter: boolean;
  fullCapturePatterns: string[];
}

export interface ProxyReplayRequest {
  method: string;
  url: string;
  headers: ProxyHeaderEntry[];
  bodyText: string | null;
  forceFullCapture: boolean;
  skipTlsVerify: boolean;
}

export interface RunningAppInfo {
  name: string;
  seenInProxy: boolean;
  deviceLabel?: string | null;
  deviceKind?: string | null;
}

export type ProxyLanDeviceKind = "phone" | "tablet" | "desktop" | "unknown";

export interface ProxyLanDeviceInfo {
  ip: string;
  clientApp: string;
  deviceKind: ProxyLanDeviceKind;
  deviceLabel: string;
  model: string;
  os: string;
  confidence: number;
  source: string;
  firstSeenAt: number;
  lastTarget: string;
}

export interface ProxyLanPopupState {
  devices: ProxyLanDeviceInfo[];
  seq: number;
}

export interface ProxyNavigatePayload {
  subView: "traffic" | "filters";
  highlightApps: string[];
}

export interface ImageEditSource {
  kind: "clipboard" | "media" | "noteAttachment";
  id: string;
}

export interface ImageEditRequest {
  relPath: string;
  title?: string;
  source?: ImageEditSource;
  originalPng?: Blob;
}
