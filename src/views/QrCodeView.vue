<script setup lang="ts">
import { computed, onActivated, ref, watch } from "vue";
import { save as saveFileDialog } from "@tauri-apps/plugin-dialog";
import { api } from "@/api/tauri";
import { useI18n } from "@/i18n";
import { useAppStore } from "@/stores/app";
import { useToastStore } from "@/stores/toast";
import { encodeQrCode, qrMatrixToSvgPath, type QrEccLevel } from "@/utils/qrcode";
import { safeDecodeUrlForDisplay, safeEncodeUrlFromDisplay } from "@/utils/urlCodec";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import QrUrlEditor from "@/components/QrUrlEditor.vue";

const { t } = useI18n();
const appStore = useAppStore();
const toast = useToastStore();

const inputText = ref("");
const ecc = ref<QrEccLevel>("M");
const exportSize = ref(512);
const fgColor = ref("#111827");
const bgColor = ref("#ffffff");
const advancedMode = ref(false);
const inputEl = ref<HTMLTextAreaElement | null>(null);
const editorEl = ref<HTMLElement | null>(null);
const scroll = { input: 0, editor: 0 };

function restoreScroll() {
  if (inputEl.value) inputEl.value.scrollTop = scroll.input;
  if (editorEl.value) editorEl.value.scrollTop = scroll.editor;
}

onActivated(restoreScroll);

function resetScroll() {
  scroll.input = scroll.editor = 0;
  restoreScroll();
}

const activeQrHotkey = computed(() => {
  if (appStore.settings.hotkeys.paused) return "";
  return (appStore.settings.hotkeys.openQrcode || "").trim();
});

const subtitleText = computed(() =>
  activeQrHotkey.value
    ? t("qr.subtitleWithHotkey", { hotkey: activeQrHotkey.value })
    : t("qr.subtitleNoHotkey")
);

watch(
  () => appStore.pendingQrSeq,
  () => {
    if (appStore.pendingQrUrl) {
      if (inputText.value !== appStore.pendingQrUrl) resetScroll();
      inputText.value = appStore.pendingQrUrl;
      appStore.pendingQrUrl = null;
    }
  },
  { immediate: true }
);

const trimmed = computed(() => inputText.value.trim());

const textareaDisplayValue = computed(() =>
  advancedMode.value ? safeDecodeUrlForDisplay(inputText.value) : inputText.value
);

function onTextareaInput(e: Event) {
  const val = (e.target as HTMLTextAreaElement).value;
  inputText.value = advancedMode.value ? safeEncodeUrlFromDisplay(val) : val;
}

const qrMatrix = computed(() => {
  if (!trimmed.value) return null;
  return encodeQrCode(trimmed.value, ecc.value);
});

const svgData = computed(() => {
  if (!qrMatrix.value) return null;
  return qrMatrixToSvgPath(qrMatrix.value, 2);
});

const isTooLong = computed(() => Boolean(trimmed.value) && !qrMatrix.value);

function clearInput() {
  resetScroll();
  inputText.value = "";
}

function renderQrToPngBase64(): string | null {
  const mat = qrMatrix.value;
  if (!mat) return null;
  const quiet = 3;
  const totalMods = mat.size + quiet * 2;
  const pxSize = Math.max(128, Math.min(2048, exportSize.value));
  const canvas = document.createElement("canvas");
  canvas.width = pxSize;
  canvas.height = pxSize;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;

  ctx.fillStyle = bgColor.value;
  ctx.fillRect(0, 0, pxSize, pxSize);
  ctx.fillStyle = fgColor.value;

  const cell = pxSize / totalMods;
  for (let y = 0; y < mat.size; y++) {
    const row = mat.modules[y];
    for (let x = 0; x < mat.size; x++) {
      if (row[x]) {
        const px = Math.floor((x + quiet) * cell);
        const py = Math.floor((y + quiet) * cell);
        const pw = Math.ceil((x + quiet + 1) * cell) - px;
        const ph = Math.ceil((y + quiet + 1) * cell) - py;
        ctx.fillRect(px, py, pw, ph);
      }
    }
  }
  return canvas.toDataURL("image/png").replace(/^data:image\/png;base64,/, "");
}

async function copyPng() {
  const b64 = renderQrToPngBase64();
  if (!b64) return;
  try {
    await api.copyImageBase64ToClipboard(b64);
    toast.success(t("qr.copiedPng"));
  } catch (err) {
    toast.error(t("pin.opFailed", { err: String(err) }));
  }
}

async function savePng() {
  const b64 = renderQrToPngBase64();
  if (!b64) return;
  try {
    const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
    const dest = await saveFileDialog({
      defaultPath: `qrcode-${stamp}.png`,
      filters: [{ name: "PNG Image", extensions: ["png"] }],
    });
    if (!dest) return;
    await api.saveImageBase64ToPath(b64, dest);
    toast.success(t("qr.savedPng"));
  } catch (err) {
    toast.error(t("pin.opFailed", { err: String(err) }));
  }
}

async function pinQr() {
  const b64 = renderQrToPngBase64();
  if (!b64) return;
  try {
    await api.openPinFromBase64(b64, 320, 320);
    toast.success(t("qr.pinned"));
  } catch (err) {
    toast.error(t("main.pinFailed", { err: String(err) }));
  }
}
</script>

<template>
  <div class="h-full flex flex-col gap-4 min-h-0">
    <!-- Header -->
    <div class="flex items-center justify-between gap-3">
      <div>
        <h1 class="text-[20px] font-bold tracking-tight text-[var(--text-primary)]">
          {{ t("qr.title") }}
        </h1>
        <p class="text-[12.5px] text-[var(--text-muted)] mt-0.5">
          {{ subtitleText }}
        </p>
      </div>
      <AppButton
        v-if="appStore.qrReturnTab"
        size="sm"
        @click="appStore.returnFromQr()"
      >
        <AppIcon name="undo" :size="14" />
        {{
          appStore.qrReturnTab === "proxy"
            ? t("qr.backToProxy")
            : t("qr.backToPrev")
        }}
      </AppButton>
    </div>

    <!-- Input Card -->
    <div class="panel-card p-4 space-y-3">
      <!-- Top options & actions row -->
      <div class="flex flex-wrap items-center gap-x-4 gap-y-2 text-[12.5px] text-[var(--text-secondary)]">
        <label class="inline-flex items-center gap-1.5">
          <span>{{ t("qr.eccLabel") }}</span>
          <select
            v-model="ecc"
            class="h-7.5 px-2 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[12.5px]"
          >
            <option value="L">L (7%)</option>
            <option value="M">M (15%)</option>
            <option value="Q">Q (25%)</option>
            <option value="H">H (30%)</option>
          </select>
        </label>

        <label class="inline-flex items-center gap-1.5">
          <span>{{ t("qr.sizeLabel") }}</span>
          <select
            v-model.number="exportSize"
            class="h-7.5 px-2 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[12.5px] font-mono"
          >
            <option :value="256">256 × 256</option>
            <option :value="512">512 × 512</option>
            <option :value="1024">1024 × 1024</option>
          </select>
        </label>

        <label class="inline-flex items-center gap-1.5 cursor-pointer">
          <span>{{ t("qr.fgColor") }}</span>
          <input
            v-model="fgColor"
            type="color"
            class="w-6 h-6 rounded border border-[var(--border-subtle)] bg-transparent cursor-pointer"
          />
        </label>

        <label class="inline-flex items-center gap-1.5 cursor-pointer">
          <span>{{ t("qr.bgColor") }}</span>
          <input
            v-model="bgColor"
            type="color"
            class="w-6 h-6 rounded border border-[var(--border-subtle)] bg-transparent cursor-pointer"
          />
        </label>

        <div class="ml-auto flex items-center gap-2">
          <span
            v-if="inputText.length > 0"
            class="text-[11.5px] font-mono text-[var(--text-muted)]"
          >
            {{ t("qr.charCount", { n: inputText.length }) }}
          </span>
          <AppButton
            v-if="inputText.length > 0"
            size="xs"
            variant="ghost"
            @click="clearInput"
          >
            {{ t("qr.clear") }}
          </AppButton>
          <AppButton
            size="xs"
            variant="secondary"
            :active="advancedMode"
            @click="advancedMode = !advancedMode"
          >
            <AppIcon name="link" :size="13" /> {{ t("qr.advancedMode") }}
          </AppButton>
        </div>
      </div>

      <textarea
        ref="inputEl"
        @scroll="scroll.input = inputEl?.scrollTop ?? 0"
        :value="textareaDisplayValue"
        rows="3"
        :placeholder="t('qr.inputPlaceholder')"
        class="w-full p-3 rounded-[10px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)] text-[14px] leading-relaxed text-[var(--text-primary)] placeholder:text-[var(--text-muted)] resize-none selectable"
        @input="onTextareaInput"
      />
    </div>

    <!-- Live QR Preview & Advanced URL Editor -->
    <div
      class="flex-1 panel-card min-h-0 overflow-hidden flex"
      :class="advancedMode ? 'flex-row items-stretch' : 'flex-col items-center justify-center p-4'"
    >
      <!-- Left: URL Parameters Editor (Advanced Mode) -->
      <div
        v-if="advancedMode"
        ref="editorEl"
        @scroll="scroll.editor = editorEl?.scrollTop ?? 0"
        class="flex-1 min-w-0 flex flex-col p-3.5 overflow-y-auto gap-3"
      >
        <div class="flex items-center justify-between gap-2">
          <span class="text-[12.5px] font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
            <AppIcon name="globe" :size="14" class="text-[var(--accent)]" />
            {{ t("qr.urlStructure") }}
          </span>
        </div>

        <QrUrlEditor v-model="inputText" />
      </div>

      <!-- Right (or Full-width in Normal Mode): QR Preview Area -->
      <div
        class="flex flex-col items-center justify-center gap-3.5 min-h-0 overflow-hidden"
        :class="
          advancedMode
            ? 'w-[46%] min-w-[350px] max-w-[480px] shrink-0 border-l border-[var(--border-subtle)] p-4'
            : 'w-full h-full'
        "
      >
        <template v-if="svgData">
          <div class="flex-1 min-h-0 w-full flex items-center justify-center">
            <div
              class="h-full max-w-full aspect-square p-2 rounded-2xl border border-[var(--border-subtle)] shadow-lg flex items-center justify-center"
              :class="advancedMode ? 'max-h-[300px]' : 'max-h-[340px]'"
              :style="{ backgroundColor: bgColor }"
            >
              <svg
                :viewBox="svgData.viewBox"
                class="w-full h-full block"
                shape-rendering="crispEdges"
              >
                <rect width="100%" height="100%" :fill="bgColor" />
                <path :d="svgData.path" :fill="fgColor" />
              </svg>
            </div>
          </div>

          <div class="shrink-0 flex flex-wrap items-center justify-center gap-2">
            <AppButton size="sm" variant="primary" @click="copyPng">
              <AppIcon name="copy" :size="14" /> {{ t("qr.copyPng") }}
            </AppButton>
            <AppButton size="sm" @click="savePng">
              <AppIcon name="download" :size="14" /> {{ t("qr.savePng") }}
            </AppButton>
            <AppButton size="sm" variant="ghost" @click="pinQr">
              <AppIcon name="pin" :size="14" /> {{ t("qr.pinQr") }}
            </AppButton>
          </div>
        </template>

        <div
          v-else-if="isTooLong"
          class="text-center text-[13.5px] text-[var(--danger)] max-w-md px-4"
        >
          {{ t("qr.tooLong") }}
        </div>

        <div
          v-else
          class="flex flex-col items-center justify-center text-[var(--text-muted)] gap-2.5 text-center px-4"
        >
          <AppIcon name="qrcode" :size="38" class="opacity-40" />
          <p class="text-[13.5px]">{{ t("qr.emptyHint") }}</p>
        </div>
      </div>
    </div>
  </div>
</template>
