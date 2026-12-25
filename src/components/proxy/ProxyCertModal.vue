<script setup lang="ts">
import { computed, ref } from "vue";
import { api } from "@/api/tauri";
import { useI18n } from "@/i18n";
import { useToastStore } from "@/stores/toast";
import { encodeQrCode, qrMatrixToSvgPath } from "@/utils/qrcode";
import type { ProxyStatus } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppModal from "@/components/ui/AppModal.vue";
import AppSwitch from "@/components/ui/AppSwitch.vue";

const props = defineProps<{
  open: boolean;
  status: ProxyStatus;
}>();

const emit = defineEmits<{
  close: [];
  updated: [status: ProxyStatus];
  toggleLan: [allowLan: boolean];
}>();

const { t } = useI18n();
const toast = useToastStore();
const busy = ref(false);

const lanHost = computed(() => props.status.lanIp || "127.0.0.1");
const lanPort = computed(() => String(props.status.port));

const mobileCertUrl = computed(() => {
  const host = props.status.allowLan
    ? props.status.lanIp || "127.0.0.1"
    : "127.0.0.1";
  return `http://${host}:${props.status.port}/`;
});

const mobileReady = computed(
  () => props.status.running && props.status.allowLan
);

const mobileNotReadyMessage = computed(() => {
  if (!props.status.allowLan && !props.status.running) {
    return t("proxy.mobileLanNeedBoth");
  }
  if (!props.status.allowLan) {
    return t("proxy.mobileLanNeedLan");
  }
  return t("proxy.mobileLanNeedStart");
});

const qrSvg = computed(() => {
  const matrix = encodeQrCode(mobileCertUrl.value, "M");
  if (!matrix) return null;
  return qrMatrixToSvgPath(matrix, 3);
});

const psCommand = computed(
  () =>
    `$env:HTTP_PROXY="http://127.0.0.1:${props.status.port}"; $env:HTTPS_PROXY="http://127.0.0.1:${props.status.port}"`
);

const bashCommand = computed(
  () =>
    `export HTTP_PROXY="http://127.0.0.1:${props.status.port}" HTTPS_PROXY="http://127.0.0.1:${props.status.port}"`
);

async function copyText(val: string) {
  try {
    await navigator.clipboard.writeText(val);
    toast.success(t("proxy.copied"));
  } catch {
    toast.error(t("proxy.copyFailed"));
  }
}

async function handleInstallCa() {
  busy.value = true;
  try {
    const next = await api.proxyInstallCa();
    emit("updated", next);
    toast.success(
      next.caTrusted
        ? t("proxy.caInstalledAutoHttpsToast")
        : t("proxy.caInstalledToast")
    );
  } catch (err) {
    toast.error(t("proxy.caInstallFailed", { err: String(err) }));
  } finally {
    busy.value = false;
  }
}

async function handleResetCa() {
  busy.value = true;
  try {
    const next = await api.proxyResetCa();
    emit("updated", next);
    toast.success(t("proxy.caResetToast"));
  } catch (err) {
    toast.error(String(err));
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <AppModal
    :open="props.open"
    :title="t('proxy.certModalTitle')"
    max-width="680px"
    @close="emit('close')"
  >
    <div class="space-y-4 text-[13px]">
      <!-- Local Root CA -->
      <div class="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div class="flex items-center gap-2 min-w-0 font-semibold text-[14px]">
            <AppIcon
              :name="props.status.caTrusted ? 'shield-check' : 'shield'"
              :size="16"
              :class="props.status.caTrusted ? 'text-[var(--success)]' : 'text-[var(--warning)]'"
            />
            <span class="truncate">{{ t("proxy.localCaTitle") }}</span>
            <span
              class="px-2 py-0.5 rounded-md text-[11px] font-medium shrink-0 whitespace-nowrap"
              :class="
                props.status.caTrusted
                  ? 'bg-[var(--success)]/15 text-[var(--success)]'
                  : 'bg-[var(--warning)]/15 text-[var(--warning)]'
              "
            >
              {{
                props.status.caTrusted
                  ? t("proxy.caTrusted")
                  : props.status.caExists
                  ? t("proxy.caUntrusted")
                  : t("proxy.caNotCreated")
              }}
            </span>
          </div>
          <div class="flex items-center gap-2 shrink-0">
            <AppButton
              size="xs"
              :variant="props.status.caTrusted ? 'secondary' : 'primary'"
              :disabled="busy"
              @click="handleInstallCa"
            >
              {{ t("proxy.installCaBtn") }}
            </AppButton>
            <AppButton
              v-if="props.status.caExists"
              size="xs"
              variant="ghost"
              :disabled="busy"
              @click="handleResetCa"
            >
              {{ t("proxy.resetCaBtn") }}
            </AppButton>
          </div>
        </div>
        <p class="text-[12px] text-[var(--text-muted)] leading-relaxed">
          {{ t("proxy.localCaDesc") }}
        </p>
        <div
          v-if="props.status.caFingerprint"
          class="text-[11px] font-mono text-[var(--text-secondary)] bg-[var(--bg-surface)] border border-[var(--border-subtle)]/70 px-2.5 py-1.5 rounded-lg break-all selectable"
        >
          SHA-256: {{ props.status.caFingerprint }}
        </div>
      </div>

      <!-- Mobile LAN QR Setup -->
      <div class="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3">
        <div class="flex flex-wrap items-start sm:items-center justify-between gap-2.5">
          <div class="min-w-0">
            <div class="font-semibold text-[14px]">{{ t("proxy.mobileLanTitle") }}</div>
            <div class="text-[12px] text-[var(--text-muted)] mt-0.5">
              {{ t("proxy.mobileLanDesc") }}
            </div>
          </div>
          <label class="inline-flex items-center gap-2 text-[12px] text-[var(--text-secondary)] whitespace-nowrap shrink-0 cursor-pointer">
            <span>{{ t("proxy.allowLan") }}</span>
            <AppSwitch
              :model-value="props.status.allowLan"
              @update:model-value="emit('toggleLan', $event)"
            />
          </label>
        </div>

        <div
          v-if="!mobileReady"
          class="px-3 py-2 rounded-lg bg-[var(--warning)]/12 border border-[var(--warning)]/30 text-[12px] text-[var(--text-primary)] leading-relaxed"
        >
          {{ mobileNotReadyMessage }}
        </div>

        <div class="flex flex-col sm:flex-row items-center sm:items-start gap-4">
          <div v-if="qrSvg" class="shrink-0 flex flex-col items-center gap-1.5">
            <div
              class="w-[128px] h-[128px] p-2 rounded-xl bg-white border border-[var(--border-subtle)] transition-opacity"
              :class="!mobileReady && 'opacity-45'"
            >
              <svg :viewBox="qrSvg.viewBox" class="w-full h-full">
                <path :d="qrSvg.path" fill="#111111" />
              </svg>
            </div>
            <span class="text-[11px] text-[var(--text-muted)] text-center">
              {{ t("proxy.qrCaption") }}
            </span>
          </div>

          <div class="flex-1 min-w-0 w-full space-y-2.5 text-[12px]">
            <!-- Split Host / IP and Port -->
            <div class="grid grid-cols-1 sm:grid-cols-[minmax(0,1.4fr)_minmax(0,0.85fr)] gap-2">
              <div class="min-w-0 space-y-1">
                <div class="text-[11.5px] font-medium text-[var(--text-muted)]">
                  {{ t("proxy.lanHost") }}
                </div>
                <div class="flex items-center justify-between gap-1.5 px-2.5 py-1.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)]/70">
                  <code class="min-w-0 truncate font-mono text-[13px] font-semibold text-[var(--text-primary)] selectable">
                    {{ lanHost }}
                  </code>
                  <AppButton
                    size="xs"
                    variant="ghost"
                    class="!px-1.5 !py-1 shrink-0"
                    :title="t('common.copy')"
                    :aria-label="t('common.copy')"
                    @click="copyText(lanHost)"
                  >
                    <AppIcon name="copy" :size="12" />
                  </AppButton>
                </div>
              </div>

              <div class="min-w-0 space-y-1">
                <div class="text-[11.5px] font-medium text-[var(--text-muted)]">
                  {{ t("proxy.lanPort") }}
                </div>
                <div class="flex items-center justify-between gap-1.5 px-2.5 py-1.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)]/70">
                  <code class="min-w-0 truncate font-mono text-[13px] font-semibold text-[var(--text-primary)] selectable">
                    {{ lanPort }}
                  </code>
                  <AppButton
                    size="xs"
                    variant="ghost"
                    class="!px-1.5 !py-1 shrink-0"
                    :title="t('common.copy')"
                    :aria-label="t('common.copy')"
                    @click="copyText(lanPort)"
                  >
                    <AppIcon name="copy" :size="12" />
                  </AppButton>
                </div>
              </div>
            </div>

            <div
              v-if="props.status.allowLan && !props.status.lanIp"
              class="text-[11.5px] text-[var(--warning)] leading-snug"
            >
              {{ t("proxy.lanIpMissing") }}
            </div>

            <!-- Certificate Portal URL -->
            <div class="min-w-0 space-y-1">
              <div class="text-[11.5px] font-medium text-[var(--text-muted)]">
                {{ t("proxy.certUrl") }}
              </div>
              <div class="flex items-center justify-between gap-1.5 px-2.5 py-1.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)]/70">
                <code class="min-w-0 truncate font-mono text-[12px] text-[var(--text-primary)] selectable">
                  {{ mobileCertUrl }}
                </code>
                <AppButton
                  size="xs"
                  variant="ghost"
                  class="!px-1.5 !py-1 shrink-0"
                  :title="t('common.copy')"
                  :aria-label="t('common.copy')"
                  @click="copyText(mobileCertUrl)"
                >
                  <AppIcon name="copy" :size="12" />
                </AppButton>
              </div>
            </div>
          </div>
        </div>

        <!-- Beginner Step-by-Step Guide -->
        <div class="rounded-lg bg-[var(--bg-surface)]/80 border border-[var(--border-subtle)]/70 p-3 space-y-2 text-[12px] leading-relaxed text-[var(--text-secondary)]">
          <div class="font-medium text-[var(--text-primary)]">
            {{ t("proxy.mobileGuideTitle") }}
          </div>
          <ol class="space-y-2">
            <li class="flex items-start gap-2">
              <span class="mt-0.5 w-4 h-4 rounded-full bg-[var(--accent)]/12 text-[var(--accent)] text-[10.5px] font-semibold inline-flex items-center justify-center shrink-0">1</span>
              <div class="min-w-0">
                <span class="font-medium text-[var(--text-primary)]">{{ t("proxy.mobileStep1Title") }}：</span>
                <span>{{ t("proxy.mobileStep1Desc") }}</span>
              </div>
            </li>
            <li class="flex items-start gap-2">
              <span class="mt-0.5 w-4 h-4 rounded-full bg-[var(--accent)]/12 text-[var(--accent)] text-[10.5px] font-semibold inline-flex items-center justify-center shrink-0">2</span>
              <div class="min-w-0 space-y-0.5">
                <div class="font-medium text-[var(--text-primary)]">{{ t("proxy.mobileStep2Title") }}</div>
                <div class="text-[11.5px]">
                  <span class="font-medium text-[var(--text-secondary)]">{{ t("proxy.mobileStep2IosLabel") }}：</span>{{ t("proxy.mobileStep2Ios") }}
                </div>
                <div class="text-[11.5px]">
                  <span class="font-medium text-[var(--text-secondary)]">{{ t("proxy.mobileStep2AndroidLabel") }}：</span>{{ t("proxy.mobileStep2Android") }}
                </div>
              </div>
            </li>
            <li class="flex items-start gap-2">
              <span class="mt-0.5 w-4 h-4 rounded-full bg-[var(--accent)]/12 text-[var(--accent)] text-[10.5px] font-semibold inline-flex items-center justify-center shrink-0">3</span>
              <div class="min-w-0 space-y-0.5">
                <div>
                  <span class="font-medium text-[var(--text-primary)]">{{ t("proxy.mobileStep3Title") }}：</span>
                  <span>{{ t("proxy.mobileStep3Desc") }}</span>
                </div>
                <div class="text-[11.5px]">
                  <span class="font-medium text-[var(--text-secondary)]">{{ t("proxy.mobileStep2IosLabel") }}：</span>{{ t("proxy.mobileStep3Ios") }}
                </div>
                <div class="text-[11.5px]">
                  <span class="font-medium text-[var(--text-secondary)]">{{ t("proxy.mobileStep2AndroidLabel") }}：</span>{{ t("proxy.mobileStep3Android") }}
                </div>
              </div>
            </li>
          </ol>
          <div class="pt-1.5 border-t border-[var(--border-subtle)]/70 text-[11.5px] text-[var(--text-muted)]">
            {{ t("proxy.mobileStepTip") }}
          </div>
        </div>
      </div>

      <!-- Terminal / CLI Env Snippets -->
      <div class="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5">
        <div class="font-semibold text-[13.5px]">{{ t("proxy.cliEnvTitle") }}</div>
        <div class="space-y-2">
          <div class="space-y-1">
            <div class="text-[11.5px] font-medium text-[var(--text-muted)]">PowerShell</div>
            <div class="flex items-center gap-1.5">
              <code class="flex-1 min-w-0 px-2.5 py-1.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)]/70 font-mono text-[11px] text-[var(--text-primary)] overflow-x-auto whitespace-nowrap selectable">
                {{ psCommand }}
              </code>
              <AppButton
                size="xs"
                variant="ghost"
                class="!px-1.5 !py-1 shrink-0"
                :title="t('common.copy')"
                :aria-label="t('common.copy')"
                @click="copyText(psCommand)"
              >
                <AppIcon name="copy" :size="12" />
              </AppButton>
            </div>
          </div>
          <div class="space-y-1">
            <div class="text-[11.5px] font-medium text-[var(--text-muted)]">Bash / Zsh</div>
            <div class="flex items-center gap-1.5">
              <code class="flex-1 min-w-0 px-2.5 py-1.5 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)]/70 font-mono text-[11px] text-[var(--text-primary)] overflow-x-auto whitespace-nowrap selectable">
                {{ bashCommand }}
              </code>
              <AppButton
                size="xs"
                variant="ghost"
                class="!px-1.5 !py-1 shrink-0"
                :title="t('common.copy')"
                :aria-label="t('common.copy')"
                @click="copyText(bashCommand)"
              >
                <AppIcon name="copy" :size="12" />
              </AppButton>
            </div>
          </div>
        </div>
      </div>
    </div>

    <template #footer>
      <AppButton size="sm" @click="emit('close')">{{ t("common.close") }}</AppButton>
    </template>
  </AppModal>
</template>
