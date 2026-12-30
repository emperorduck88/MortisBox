<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, safeListen } from "@/api/tauri";
import { useToastStore } from "@/stores/toast";
import { useI18n } from "@/i18n";
import { formatDuration, FPS_PRESETS, RESOLUTION_PRESETS } from "@/utils/format";
import type {
  AudioDeviceInfo,
  DisplayInfo,
  RecordingRegion,
  RecordingState,
} from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";

const props = defineProps<{
  initialMode: "screen" | "audio";
}>();

const toast = useToastStore();
const { t } = useI18n();

const mode = ref<"screen" | "audio">(props.initialMode);
const displays = ref<DisplayInfo[]>([]);
const audioDevices = ref<AudioDeviceInfo[]>([]);

const selectedDisplayId = ref("");
const captureScope = ref<"fullscreen" | "region">("fullscreen");
const customRegion = ref<RecordingRegion | null>(null);
const resolution = ref<"native" | "4k" | "2k" | "1080p" | "720p" | "480p" | "360p">("native");
const fps = ref(60);
const recordSystemAudio = ref(true);
const recordMicAudio = ref(props.initialMode === "audio");
const micDeviceId = ref("default");
const audioFormat = ref<"m4a" | "mp3" | "wav">("m4a");
const actionBusy = ref(false);
const compact = ref(false);

const state = ref<RecordingState>({
  active: false,
  paused: false,
  mode: null,
  sessionId: null,
  region: null,
  elapsedMs: 0,
  rmsLevel: 0,
  width: 0,
  height: 0,
  fps: 0,
});

let unlistenState: (() => void) | null = null;
let unlistenRegion: (() => void) | null = null;
let unlistenShown: (() => void) | null = null;

const isRegionRecording = computed(() => state.value.active && state.value.region != null);
const pauseActionLabel = computed(() => t(state.value.paused ? "recorder.resume" : "recorder.pause"));

watch(() => state.value.sessionId, () => {
  compact.value = isRegionRecording.value;
});

const activeDisplay = computed(
  () =>
    displays.value.find((d) => d.id === selectedDisplayId.value) ??
    displays.value[0] ??
    null
);

const availableResolutions = computed(() => {
  const maxH =
    captureScope.value === "region" && customRegion.value
      ? customRegion.value.height
      : activeDisplay.value?.height ?? 2160;
  return RESOLUTION_PRESETS.filter((r) => r.key === "native" || r.height <= maxH).map((r) => {
    if (r.key === "native") {
      if (captureScope.value === "region" && customRegion.value) {
        return {
          ...r,
          label: t("recorder.regionNative", {
            w: customRegion.value.width,
            h: customRegion.value.height,
          }),
        };
      }
      return {
        ...r,
        label: t("res.native"),
      };
    }
    return r;
  });
});

const availableFps = computed(() => {
  const maxHz = Math.max(60, activeDisplay.value?.refreshRateHz ?? 60);
  const set = new Set<number>(FPS_PRESETS.filter((f) => f <= maxHz));
  set.add(maxHz);
  return Array.from(set).sort((a, b) => b - a);
});

watch(activeDisplay, (disp, prev) => {
  if (disp && prev && disp.id !== prev.id) {
    customRegion.value = null;
    captureScope.value = "fullscreen";
  }
  const maxHz = Math.max(60, disp?.refreshRateHz ?? 60);
  if (fps.value > maxHz) {
    fps.value = maxHz;
  }
});

async function refreshDevices() {
  if (state.value.active) return;
  try {
    const [dList, aList, cur] = await Promise.all([
      api.listDisplays(),
      api.listAudioDevices(),
      api.getRecordingState(),
    ]);
    displays.value = dList;
    audioDevices.value = aList;
    if (!dList.some((d) => d.id === selectedDisplayId.value)) {
      selectedDisplayId.value = dList.find((d) => d.isPrimary)?.id ?? dList[0]?.id ?? "";
    }
    if (!aList.some((a) => a.id === micDeviceId.value)) {
      micDeviceId.value = aList.find((a) => a.isDefault)?.id ?? aList[0]?.id ?? "default";
    }
    state.value = cur;
  } catch {
    // ignore in browser preview
  }
}

function onWindowFocus() {
  void refreshDevices();
}

async function loadSavedRecorderDefaults() {
  try {
    const s = await api.getSettings();
    const r = s.recorder;
    if (r) {
      resolution.value = r.defaultResolution || "native";
      fps.value = r.defaultFps || 60;
      recordSystemAudio.value = r.recordSystemAudio;
      recordMicAudio.value = props.initialMode === "audio" ? true : r.recordMicAudio;
      if (r.micDeviceId) micDeviceId.value = r.micDeviceId;
      audioFormat.value = r.audioFormat || "m4a";
    }
  } catch {
    // ignore in browser preview
  }
}

onMounted(async () => {
  await loadSavedRecorderDefaults();
  await refreshDevices();
  window.addEventListener("focus", onWindowFocus);
  unlistenState = await safeListen<RecordingState>("recording-state", (next) => {
    state.value = next;
  });
  unlistenRegion = await safeListen<RecordingRegion>("recording-region-picked", (reg) => {
    customRegion.value = reg;
    captureScope.value = "region";
    resolution.value = "native";
  });
  unlistenShown = await safeListen<string>("recorder-bar-shown", () => {
    void refreshDevices();
  });
});

onBeforeUnmount(() => {
  window.removeEventListener("focus", onWindowFocus);
  unlistenState?.();
  unlistenRegion?.();
  unlistenShown?.();
});

async function startDrag() {
  await getCurrentWindow().startDragging();
}

async function setCompact(next: boolean) {
  if (actionBusy.value) return;
  actionBusy.value = true;
  const sessionId = state.value.sessionId;
  try {
    await api.setRegionRecorderBarCompact(next);
    if (state.value.sessionId === sessionId) compact.value = next;
  } catch (err) {
    toast.error(String(err));
  } finally {
    actionBusy.value = false;
  }
}

async function hideControls() {
  try {
    await getCurrentWindow().hide();
  } catch (err) {
    toast.error(String(err));
  }
}

async function handlePickRegion() {
  try {
    await api.pickRecordingRegion(selectedDisplayId.value || undefined);
  } catch (err) {
    toast.error(t("recorder.pickRegionFailed", { err: String(err) }));
  }
}

function switchScope(next: "fullscreen" | "region") {
  captureScope.value = next;
  if (next === "region" && !customRegion.value) {
    void handlePickRegion();
  }
}

async function handleStart() {
  if (actionBusy.value) return;
  if (mode.value === "screen" && captureScope.value === "region" && !customRegion.value) {
    toast.warning(t("recorder.warnPickRegion"));
    void handlePickRegion();
    return;
  }
  actionBusy.value = true;
  try {
    state.value = await api.startRecording({
      mode: mode.value,
      displayId: selectedDisplayId.value || undefined,
      region: mode.value === "screen" && captureScope.value === "region" ? customRegion.value : null,
      resolution: resolution.value,
      fps: fps.value,
      recordSystemAudio: recordSystemAudio.value,
      recordMicAudio: recordMicAudio.value,
      micDeviceId: micDeviceId.value,
      audioFormat: audioFormat.value,
    });
    void api
      .saveRecorderSettings({
        defaultResolution: resolution.value,
        defaultFps: fps.value,
        recordSystemAudio: recordSystemAudio.value,
        recordMicAudio: recordMicAudio.value,
        micDeviceId: micDeviceId.value,
        audioFormat: audioFormat.value,
      })
      .catch(() => {});
  } catch (err) {
    toast.error(t("recorder.startFailed", { err: String(err) }));
  } finally {
    actionBusy.value = false;
  }
}

async function handlePauseResume() {
  if (actionBusy.value) return;
  actionBusy.value = true;
  try {
    state.value = state.value.paused
      ? await api.resumeRecording()
      : await api.pauseRecording();
  } catch (err) {
    toast.error(String(err));
  } finally {
    actionBusy.value = false;
  }
}

async function handleStopAndEdit() {
  if (actionBusy.value) return;
  const wasRegionRecording = isRegionRecording.value;
  actionBusy.value = true;
  try {
    const draft = await api.stopRecording();
    await api.openMediaEditor(draft);
    await getCurrentWindow().close();
  } catch (err) {
    if (wasRegionRecording && !state.value.active) {
      await api.openRecorderBar("screen").catch(() => {});
    }
    toast.error(t("recorder.stopFailed", { err: String(err) }));
  } finally {
    actionBusy.value = false;
  }
}

async function handleCancel() {
  if (actionBusy.value) return;
  actionBusy.value = true;
  try {
    if (state.value.active) {
      await api.cancelRecording();
    }
  } catch {
    // Always allow closing the floating recorder bar
  } finally {
    actionBusy.value = false;
    try {
      await getCurrentWindow().destroy();
    } catch {
      await getCurrentWindow().close();
    }
  }
}
</script>

<template>
  <div
    v-if="isRegionRecording && compact"
    class="w-full h-full app-surface border border-[var(--border-strong)] rounded-xl px-2 flex items-center gap-1 overflow-hidden"
  >
    <div class="flex-1 h-full flex items-center gap-2 pl-1 cursor-move" @mousedown.left="startDrag">
      <span
        class="size-2 shrink-0 rounded-full"
        :class="state.paused ? 'bg-[var(--warning)]' : 'bg-[var(--danger)] animate-pulse'"
        :title="t(state.paused ? 'recorder.paused' : 'recorder.recordingScreen')"
      />
      <span class="font-mono font-semibold text-sm tabular-nums">{{ formatDuration(state.elapsedMs) }}</span>
    </div>
    <AppButton
      size="xs" variant="ghost" class="size-8 !p-0 shrink-0" :disabled="actionBusy"
      :title="pauseActionLabel" :aria-label="pauseActionLabel" @click="handlePauseResume"
    >
      <AppIcon :name="state.paused ? 'play' : 'pause'" :size="15" />
    </AppButton>
    <AppButton
      size="xs" variant="primary" class="size-8 !p-0 shrink-0" :disabled="actionBusy"
      :title="t('recorder.stopAndPreview')" :aria-label="t('recorder.stopAndPreview')" @click="handleStopAndEdit"
    >
      <AppIcon name="stop" :size="15" />
    </AppButton>
    <AppButton
      size="xs" variant="ghost" class="size-8 !p-0 shrink-0" :disabled="actionBusy"
      :title="t('recorder.expand')" :aria-label="t('recorder.expand')" @click="setCompact(false)"
    >
      <AppIcon name="maximize" :size="14" />
    </AppButton>
  </div>
  <div v-else class="w-full h-full app-surface border border-[var(--border-strong)] rounded-2xl overflow-hidden flex flex-col">
    <!-- Draggable title bar -->
    <div
      class="h-10 px-3.5 bg-[var(--bg-sidebar)] border-b border-[var(--border-subtle)] flex items-center justify-between cursor-move shrink-0"
      @mousedown.left="startDrag"
    >
      <div class="flex items-center gap-2 text-[13.5px] font-semibold">
        <span
          class="w-2.5 h-2.5 rounded-full"
          :class="
            state.active
              ? state.paused
                ? 'bg-[var(--warning)]'
                : 'bg-[var(--danger)] animate-pulse'
              : 'bg-[var(--accent)]'
          "
        />
        <span>
          {{
            state.active
              ? state.mode === "audio"
                ? t("recorder.recordingAudio")
                : t("recorder.recordingScreen")
              : t("recorder.title")
          }}
        </span>
      </div>
      <div class="flex items-center gap-1" @mousedown.stop>
        <template v-if="isRegionRecording">
          <AppButton
            size="xs" variant="ghost" class="size-7 !p-0" :disabled="actionBusy"
            :title="t('recorder.collapse')" :aria-label="t('recorder.collapse')" @click="setCompact(true)"
          >
            <AppIcon name="minimize" :size="14" />
          </AppButton>
          <AppButton
            size="xs" variant="ghost" class="size-7 !p-0" :disabled="actionBusy"
            :title="t('recorder.hide')" :aria-label="t('recorder.hide')" @click="hideControls"
          >
            <AppIcon name="win-min" :size="14" />
          </AppButton>
        </template>
        <AppButton v-else size="xs" variant="ghost" class="size-7 !p-0" :disabled="actionBusy" @click="handleCancel">
          <AppIcon name="close" :size="14" />
        </AppButton>
      </div>
    </div>

    <!-- Pre-recording setup -->
    <div v-if="!state.active" class="p-3.5 space-y-3 flex-1 overflow-y-auto text-[13px]">
      <div class="flex rounded-[10px] bg-[var(--bg-elevated)] p-1 border border-[var(--border-subtle)]">
        <button
          type="button"
          class="flex-1 py-1.5 rounded-[7px] font-medium cursor-pointer transition-colors"
          :class="mode === 'screen' ? 'bg-[var(--accent)] text-white' : 'text-[var(--text-secondary)]'"
          @click="mode = 'screen'"
        >
          {{ t("recorder.screenMode") }}
        </button>
        <button
          type="button"
          class="flex-1 py-1.5 rounded-[7px] font-medium cursor-pointer transition-colors"
          :class="mode === 'audio' ? 'bg-[var(--accent)] text-white' : 'text-[var(--text-secondary)]'"
          @click="mode = 'audio'"
        >
          {{ t("recorder.audioMode") }}
        </button>
      </div>

      <template v-if="mode === 'screen'">
        <!-- Display info: compact read-only label when single active display, dropdown when multi-monitor -->
        <div class="space-y-1">
          <div class="flex items-center justify-between text-[12px] text-[var(--text-muted)]">
            <span>{{ t("recorder.targetDisplay") }}</span>
            <span v-if="activeDisplay" class="font-mono text-[11.5px]">
              {{ activeDisplay.width }}×{{ activeDisplay.height }} · {{ activeDisplay.refreshRateHz }}Hz
            </span>
          </div>
          <select
            v-if="displays.length > 1"
            v-model="selectedDisplayId"
            class="w-full h-8.5 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px]"
          >
            <option v-for="d in displays" :key="d.id" :value="d.id">
              {{ d.name }}{{ d.isPrimary ? t("recorder.primary") : "" }} · {{ d.width }}×{{ d.height }} {{ d.refreshRateHz }}Hz
            </option>
          </select>
          <div
            v-else
            class="w-full h-8.5 px-3 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center justify-between text-[13px]"
          >
            <span class="truncate font-semibold">{{ activeDisplay?.name || t("recorder.primaryFallback") }}</span>
            <span class="text-[11.5px] text-[var(--text-muted)] shrink-0 ml-2">{{ t("recorder.activeDisplay") }}</span>
          </div>
        </div>

        <!-- Capture Scope: Fullscreen vs Custom Region -->
        <div class="space-y-1">
          <span class="text-[12px] text-[var(--text-muted)]">{{ t("recorder.scope") }}</span>
          <div class="flex items-center gap-2">
            <div class="flex flex-1 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] p-0.5">
              <button
                type="button"
                class="flex-1 py-1 rounded-[7px] text-[12.5px] font-medium cursor-pointer transition-colors"
                :class="
                  captureScope === 'fullscreen'
                    ? 'bg-[var(--accent)] text-white'
                    : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
                "
                @click="switchScope('fullscreen')"
              >
                {{ t("recorder.fullscreen") }}
              </button>
              <button
                type="button"
                class="flex-1 py-1 rounded-[7px] text-[12.5px] font-medium cursor-pointer transition-colors"
                :class="
                  captureScope === 'region'
                    ? 'bg-[var(--accent)] text-white'
                    : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
                "
                @click="switchScope('region')"
              >
                {{ t("recorder.region") }}
              </button>
            </div>
            <AppButton
              v-if="captureScope === 'region'"
              size="xs"
              class="shrink-0"
              @click="handlePickRegion"
            >
              {{
                customRegion
                  ? t("recorder.reselect", { w: customRegion.width, h: customRegion.height })
                  : t("recorder.pickRegion")
              }}
            </AppButton>
          </div>
        </div>

        <div class="grid grid-cols-2 gap-2.5">
          <label class="space-y-1">
            <span class="text-[12px] text-[var(--text-muted)]">{{ t("recorder.resolution") }}</span>
            <select
              v-model="resolution"
              class="w-full h-8.5 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px]"
            >
              <option v-for="r in availableResolutions" :key="r.key" :value="r.key">
                {{ r.label }}
              </option>
            </select>
          </label>

          <label class="space-y-1">
            <span class="text-[12px] text-[var(--text-muted)]">{{ t("recorder.fps") }}</span>
            <select
              v-model.number="fps"
              class="w-full h-8.5 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px]"
            >
              <option v-for="f in availableFps" :key="f" :value="f">
                {{ f }} fps{{ f === activeDisplay?.refreshRateHz ? t("recorder.fpsMax") : "" }}
              </option>
            </select>
          </label>
        </div>
      </template>

      <div class="flex items-center gap-5 pt-0.5 text-[13px]">
        <label class="inline-flex items-center gap-2 cursor-pointer">
          <input v-model="recordSystemAudio" type="checkbox" class="accent-[var(--accent)]" />
          <span>{{ t("recorder.systemAudio") }}</span>
        </label>
        <label class="inline-flex items-center gap-2 cursor-pointer">
          <input v-model="recordMicAudio" type="checkbox" class="accent-[var(--accent)]" />
          <span>{{ t("recorder.micAudio") }}</span>
        </label>
      </div>

      <label v-if="recordMicAudio && audioDevices.length > 0" class="space-y-1 block">
        <span class="text-[12px] text-[var(--text-muted)]">{{ t("recorder.micDevice") }}</span>
        <select
          v-model="micDeviceId"
          class="w-full h-8.5 px-2.5 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[13px]"
        >
          <option v-for="dev in audioDevices" :key="dev.id" :value="dev.id">
            {{ dev.name }}
          </option>
        </select>
      </label>

      <AppButton variant="primary" size="md" class="w-full mt-1" :disabled="actionBusy" @click="handleStart">
        <AppIcon :name="mode === 'screen' ? 'video' : 'mic'" :size="15" />
        {{ t("recorder.startBtn") }}
      </AppButton>
    </div>

    <div
      v-else
      class="flex flex-col flex-1"
      :class="isRegionRecording ? 'px-3.5 py-3 gap-2 justify-between' : 'p-4 gap-3.5 justify-center'"
    >
      <div class="flex items-center justify-between">
        <div class="text-[22px] leading-7 font-mono font-bold tabular-nums">
          {{ formatDuration(state.elapsedMs) }}
        </div>
        <div class="text-[12px] text-[var(--text-muted)] font-mono">
          <template v-if="state.mode === 'screen'">
            {{ state.width }}×{{ state.height }} · {{ state.fps }}fps
          </template>
          <template v-else>
            {{ state.paused ? t("recorder.paused") : t("recorder.recordingAudio") }}
          </template>
        </div>
      </div>

      <!-- Real-time audio RMS level meter -->
      <div class="space-y-1">
        <div class="flex justify-between text-[11.5px] leading-4 text-[var(--text-muted)]">
          <span>{{ t("recorder.audioLevel") }}</span>
          <span class="font-mono">{{ Math.round(state.rmsLevel * 100) }}%</span>
        </div>
        <div class="h-1.5 rounded-full bg-[var(--bg-elevated)] overflow-hidden">
          <div
            class="h-full rounded-full transition-all duration-75"
            :class="state.rmsLevel > 0.8 ? 'bg-[var(--danger)]' : 'bg-[var(--success)]'"
            :style="{ width: `${Math.min(100, Math.round(state.rmsLevel * 100))}%` }"
          />
        </div>
      </div>

      <div class="flex items-center gap-2">
        <AppButton size="sm" class="h-8 flex-1" :disabled="actionBusy" @click="handlePauseResume">
          <AppIcon :name="state.paused ? 'play' : 'pause'" :size="14" />
          {{ pauseActionLabel }}
        </AppButton>
        <AppButton size="sm" variant="primary" class="h-8 flex-1" :disabled="actionBusy" @click="handleStopAndEdit">
          <AppIcon name="stop" :size="14" />
          {{ t("recorder.stopAndPreview") }}
        </AppButton>
        <AppButton size="sm" variant="danger" class="h-8" :disabled="actionBusy" :title="t('recorder.discardTitle')" :aria-label="t('recorder.discardTitle')" @click="handleCancel">
          <AppIcon name="trash" :size="14" />
        </AppButton>
      </div>
    </div>
  </div>
</template>
