<script setup lang="ts">
import { ref, watch } from "vue";
import { useI18n } from "@/i18n";
import {
  createDefaultGlobalFault,
  DEFAULT_FAULT_STATUS,
  DEFAULT_FAULT_TIMEOUT_SEC,
  formatSecondsInput,
  MAX_FAULT_DELAY_SEC,
  MAX_FAULT_TIMEOUT_SEC,
  parseSecondsInput,
  sanitizeSecondsTyping,
} from "@/utils/faultFormat";
import type { ProxyFaultConfig, ProxyFaultMode } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppModal from "@/components/ui/AppModal.vue";
import AppSwitch from "@/components/ui/AppSwitch.vue";

const props = defineProps<{
  open: boolean;
  config: ProxyFaultConfig;
}>();

const emit = defineEmits<{
  close: [];
  save: [config: ProxyFaultConfig];
}>();

const { t } = useI18n();

const draft = ref<ProxyFaultConfig>(createDefaultGlobalFault());
const delayText = ref("");
const timeoutText = ref("30");

watch(
  () => [props.open, props.config] as const,
  ([isOpen, cfg]) => {
    if (!isOpen) return;
    draft.value = { ...cfg };
    delayText.value = formatSecondsInput(cfg.delaySec);
    timeoutText.value =
      formatSecondsInput(cfg.timeoutSec) || String(DEFAULT_FAULT_TIMEOUT_SEC);
  },
  { immediate: true }
);

function onDelayInput(e: Event) {
  const target = e.target as HTMLInputElement;
  const cleaned = sanitizeSecondsTyping(target.value);
  delayText.value = cleaned;
  target.value = cleaned;
}

function onDelayBlur() {
  const val = parseSecondsInput(delayText.value, MAX_FAULT_DELAY_SEC);
  draft.value.delaySec = val;
  delayText.value = formatSecondsInput(val);
}

function onTimeoutInput(e: Event) {
  const target = e.target as HTMLInputElement;
  const cleaned = sanitizeSecondsTyping(target.value);
  timeoutText.value = cleaned;
  target.value = cleaned;
}

function onTimeoutBlur() {
  const parsed = parseSecondsInput(timeoutText.value, MAX_FAULT_TIMEOUT_SEC);
  const val = parsed > 0 ? parsed : DEFAULT_FAULT_TIMEOUT_SEC;
  draft.value.timeoutSec = val;
  timeoutText.value = formatSecondsInput(val);
}

function setMode(mode: ProxyFaultMode) {
  draft.value.errorMode = mode;
}

function handleSave() {
  const delaySec = parseSecondsInput(delayText.value, MAX_FAULT_DELAY_SEC);
  const parsedTimeout = parseSecondsInput(timeoutText.value, MAX_FAULT_TIMEOUT_SEC);
  const timeoutSec = parsedTimeout > 0 ? parsedTimeout : DEFAULT_FAULT_TIMEOUT_SEC;
  const rate = Number.isFinite(draft.value.errorRatePct)
    ? Math.max(0, Math.min(100, draft.value.errorRatePct))
    : 100;
  const status =
    Number.isFinite(draft.value.errorStatus) &&
    draft.value.errorStatus >= 100 &&
    draft.value.errorStatus <= 599
      ? Math.round(draft.value.errorStatus)
      : DEFAULT_FAULT_STATUS;

  emit("save", {
    ...draft.value,
    delaySec,
    timeoutSec,
    errorRatePct: rate,
    errorStatus: status,
  });
}
</script>

<template>
  <AppModal
    :open="props.open"
    :title="t('proxy.faultModalTitle')"
    max-width="500px"
    @close="emit('close')"
  >
    <div class="space-y-3 text-[13px]">
      <!-- Master toggle -->
      <div class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center justify-between gap-3">
        <div class="min-w-0">
          <div class="font-semibold text-[13.5px]">{{ t("proxy.faultEnableGlobal") }}</div>
          <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.faultEnableGlobalDesc") }}</div>
        </div>
        <AppSwitch v-model="draft.enabled" class="shrink-0" />
      </div>

      <!-- Delay (single manual input in seconds, 2 decimal places) -->
      <div class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2">
        <div class="flex items-center justify-between gap-3">
          <div class="min-w-0">
            <div class="font-semibold">{{ t("proxy.faultDelayLabel") }}</div>
            <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.faultDelayHint") }}</div>
          </div>
          <div class="inline-flex items-center gap-1.5 shrink-0">
            <input
              :value="delayText"
              type="text"
              inputmode="decimal"
              placeholder="0"
              class="w-24 h-8.5 px-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[13px] text-right outline-none focus:border-[var(--accent)]"
              @input="onDelayInput"
              @blur="onDelayBlur"
            />
            <span class="text-[12.5px] font-mono text-[var(--text-muted)]">s</span>
          </div>
        </div>
      </div>

      <!-- Error injection -->
      <div class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5">
        <div class="flex items-center justify-between gap-3">
          <div class="min-w-0">
            <div class="font-semibold">{{ t("proxy.faultErrorLabel") }}</div>
            <div class="text-[11.5px] text-[var(--text-muted)]">{{ t("proxy.faultErrorHint") }}</div>
          </div>
          <AppSwitch v-model="draft.errorEnabled" class="shrink-0" />
        </div>

        <template v-if="draft.errorEnabled">
          <!-- Probability -->
          <div class="flex items-center justify-between gap-3 pt-1">
            <span class="text-[12px] text-[var(--text-secondary)] shrink-0">{{ t("proxy.faultRateLabel") }}</span>
            <div class="flex items-center gap-2 flex-1 max-w-[260px]">
              <input
                v-model.number="draft.errorRatePct"
                type="range"
                min="0"
                max="100"
                step="1"
                class="flex-1 accent-[var(--accent)] cursor-pointer"
              />
              <div class="inline-flex items-center gap-0.5 shrink-0">
                <input
                  v-model.number="draft.errorRatePct"
                  type="number"
                  min="0"
                  max="100"
                  class="w-14 h-7.5 px-1.5 rounded-md bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] text-right outline-none"
                />
                <span class="text-[12px] font-mono text-[var(--text-muted)]">%</span>
              </div>
            </div>
          </div>

          <!-- 3-mode switch -->
          <div class="grid grid-cols-3 gap-1.5 p-1 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)]">
            <button
              v-for="mode in (['status', 'timeout', 'reset'] as const)"
              :key="mode"
              type="button"
              class="h-7.5 px-2 rounded-md text-[12px] font-medium transition-colors cursor-pointer"
              :class="
                draft.errorMode === mode
                  ? 'bg-[var(--danger)] text-white shadow-sm'
                  : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
              "
              @click="setMode(mode)"
            >
              {{
                mode === "status"
                  ? t("proxy.faultModeStatus")
                  : mode === "timeout"
                  ? t("proxy.faultModeTimeout")
                  : t("proxy.faultModeReset")
              }}
            </button>
          </div>

          <!-- Mode details -->
          <div v-if="draft.errorMode === 'status'" class="space-y-2">
            <div class="flex items-center justify-between gap-3">
              <label class="text-[12px] text-[var(--text-secondary)]">{{ t("proxy.mockStatus") }}</label>
              <input
                v-model.number="draft.errorStatus"
                type="number"
                min="100"
                max="599"
                class="w-24 h-8 px-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12.5px] text-right outline-none focus:border-[var(--accent)]"
              />
            </div>
            <div>
              <label class="block text-[12px] text-[var(--text-muted)] mb-1">
                {{ t("proxy.faultErrorBodyOptional") }}
              </label>
              <textarea
                v-model="draft.errorBody"
                rows="3"
                placeholder='{"error":"MortisBox simulated error","status":503}'
                class="w-full min-w-0 p-2 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] leading-relaxed outline-none focus:border-[var(--accent)]"
              />
            </div>
          </div>

          <div v-else-if="draft.errorMode === 'timeout'" class="flex items-center justify-between gap-3">
            <span class="text-[12px] text-[var(--text-secondary)]">{{ t("proxy.faultTimeoutLabel") }}</span>
            <div class="inline-flex items-center gap-1.5 shrink-0">
              <input
                :value="timeoutText"
                type="text"
                inputmode="decimal"
                placeholder="30"
                class="w-24 h-8 px-2.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12.5px] text-right outline-none focus:border-[var(--accent)]"
                @input="onTimeoutInput"
                @blur="onTimeoutBlur"
              />
              <span class="text-[12px] font-mono text-[var(--text-muted)]">s</span>
            </div>
          </div>

          <div v-else class="text-[12px] text-[var(--text-muted)] px-1">
            {{ t("proxy.faultResetDesc") }}
          </div>
        </template>
      </div>

      <!-- Safety switches -->
      <div class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2 text-[12px]">
        <label class="flex items-center justify-between gap-3">
          <span>{{ t("proxy.faultBypassLocalhost") }}</span>
          <AppSwitch v-model="draft.bypassLocalhost" />
        </label>
        <label class="flex items-center justify-between gap-3">
          <span>{{ t("proxy.faultBypassOptions") }}</span>
          <AppSwitch v-model="draft.bypassOptions" />
        </label>
        <label class="flex items-center justify-between gap-3">
          <span>{{ t("proxy.faultApplyToMock") }}</span>
          <AppSwitch v-model="draft.applyToMock" />
        </label>
      </div>

      <p class="text-[11.5px] text-[var(--text-muted)] px-0.5">
        {{ t("proxy.faultAutoResetNote") }}
      </p>
    </div>

    <template #footer>
      <AppButton size="sm" @click="emit('close')">{{ t("common.cancel") }}</AppButton>
      <AppButton size="sm" variant="primary" @click="handleSave">
        {{ t("common.save") }}
      </AppButton>
    </template>
  </AppModal>
</template>
