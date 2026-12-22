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

const lanProxyAddr = computed(() => {
  const host = props.status.lanIp || "127.0.0.1";
  return `${host}:${props.status.port}`;
});

const mobileCertUrl = computed(() => {
  const host = props.status.allowLan
    ? props.status.lanIp || "127.0.0.1"
    : "127.0.0.1";
  return `http://${host}:${props.status.port}/`;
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
    max-width="620px"
    @close="emit('close')"
  >
    <div class="space-y-4 text-[13px]">
      <!-- Local Root CA -->
      <div class="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2.5">
        <div class="flex items-center justify-between gap-2">
          <div class="flex items-center gap-2 font-semibold text-[14px]">
            <AppIcon
              :name="props.status.caTrusted ? 'shield-check' : 'shield'"
              :size="16"
              :class="props.status.caTrusted ? 'text-[var(--success)]' : 'text-[var(--warning)]'"
            />
            <span>{{ t("proxy.localCaTitle") }}</span>
            <span
              class="px-2 py-0.5 rounded-md text-[11px] font-medium"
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
          <div class="flex items-center gap-2">
            <AppButton
              size="xs"
              variant="primary"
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
          class="text-[11px] font-mono text-[var(--text-secondary)] bg-[var(--bg-surface)] px-2.5 py-1.5 rounded-lg break-all selectable"
        >
          SHA-256: {{ props.status.caFingerprint }}
        </div>
      </div>

      <!-- Mobile LAN QR Setup -->
      <div class="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3">
        <div class="flex items-center justify-between gap-2">
          <div>
            <div class="font-semibold text-[14px]">{{ t("proxy.mobileLanTitle") }}</div>
            <div class="text-[12px] text-[var(--text-muted)]">
              {{ t("proxy.mobileLanDesc") }}
            </div>
          </div>
          <label class="inline-flex items-center gap-2 text-[12px] text-[var(--text-secondary)]">
            <span>{{ t("proxy.allowLan") }}</span>
            <AppSwitch
              :model-value="props.status.allowLan"
              @update:model-value="emit('toggleLan', $event)"
            />
          </label>
        </div>

        <div class="flex flex-col sm:flex-row items-center gap-4">
          <div
            v-if="qrSvg"
            class="w-[132px] h-[132px] p-2 rounded-xl bg-white shrink-0 border border-[var(--border-subtle)]"
          >
            <svg :viewBox="qrSvg.viewBox" class="w-full h-full">
              <path :d="qrSvg.path" fill="#111111" />
            </svg>
          </div>
          <div class="flex-1 min-w-0 space-y-2 text-[12px] text-[var(--text-secondary)]">
            <div class="flex items-center gap-2">
              <span class="text-[var(--text-muted)] shrink-0">{{ t("proxy.lanAddress") }}:</span>
              <code class="px-2 py-0.5 rounded bg-[var(--bg-surface)] font-mono text-[var(--text-primary)] selectable">
                {{ lanProxyAddr }}
              </code>
              <AppButton size="xs" variant="ghost" @click="copyText(lanProxyAddr)">
                <AppIcon name="copy" :size="12" />
              </AppButton>
            </div>
            <div class="flex items-center gap-2">
              <span class="text-[var(--text-muted)] shrink-0">{{ t("proxy.certUrl") }}:</span>
              <code class="px-2 py-0.5 rounded bg-[var(--bg-surface)] font-mono text-[var(--text-primary)] truncate selectable">
                {{ mobileCertUrl }}
              </code>
              <AppButton size="xs" variant="ghost" @click="copyText(mobileCertUrl)">
                <AppIcon name="copy" :size="12" />
              </AppButton>
            </div>
            <p class="text-[11.5px] text-[var(--text-muted)] leading-relaxed">
              {{
                props.status.running && props.status.allowLan
                  ? t("proxy.mobileLanSteps")
                  : t("proxy.mobileLanNeedStart")
              }}
            </p>
          </div>
        </div>
      </div>

      <!-- Terminal / CLI Env Snippets -->
      <div class="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2">
        <div class="font-semibold text-[13.5px]">{{ t("proxy.cliEnvTitle") }}</div>
        <div class="space-y-1.5">
          <div class="flex items-center gap-2">
            <span class="w-20 text-[11.5px] text-[var(--text-muted)] shrink-0">PowerShell</span>
            <code class="flex-1 px-2 py-1 rounded bg-[var(--bg-surface)] font-mono text-[11px] truncate selectable">
              {{ psCommand }}
            </code>
            <AppButton size="xs" variant="ghost" @click="copyText(psCommand)">
              <AppIcon name="copy" :size="12" />
            </AppButton>
          </div>
          <div class="flex items-center gap-2">
            <span class="w-20 text-[11.5px] text-[var(--text-muted)] shrink-0">Bash / Zsh</span>
            <code class="flex-1 px-2 py-1 rounded bg-[var(--bg-surface)] font-mono text-[11px] truncate selectable">
              {{ bashCommand }}
            </code>
            <AppButton size="xs" variant="ghost" @click="copyText(bashCommand)">
              <AppIcon name="copy" :size="12" />
            </AppButton>
          </div>
        </div>
      </div>
    </div>

    <template #footer>
      <AppButton size="sm" @click="emit('close')">{{ t("common.close") }}</AppButton>
    </template>
  </AppModal>
</template>
