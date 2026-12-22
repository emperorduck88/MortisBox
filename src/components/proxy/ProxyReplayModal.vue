<script setup lang="ts">
import { ref, watch } from "vue";
import { useI18n } from "@/i18n";
import type { ProxyHeaderEntry, ProxyReplayRequest } from "@/types/models";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";
import AppModal from "@/components/ui/AppModal.vue";
import AppSwitch from "@/components/ui/AppSwitch.vue";

const props = defineProps<{
  open: boolean;
  initial: ProxyReplayRequest | null;
  sending: boolean;
}>();

const emit = defineEmits<{
  close: [];
  send: [req: ProxyReplayRequest];
}>();

const { t } = useI18n();

const method = ref("GET");
const url = ref("");
const headers = ref<ProxyHeaderEntry[]>([]);
const bodyText = ref("");
const forceFullCapture = ref(true);
const skipTlsVerify = ref(false);

watch(
  () => [props.open, props.initial] as const,
  ([isOpen, init]) => {
    if (!isOpen) return;
    if (init) {
      method.value = init.method || "GET";
      url.value = init.url || "";
      headers.value = (init.headers || []).map((h) => ({ ...h }));
      bodyText.value = init.bodyText || "";
      forceFullCapture.value = init.forceFullCapture ?? true;
      skipTlsVerify.value = init.skipTlsVerify ?? false;
    } else {
      method.value = "GET";
      url.value = "https://";
      headers.value = [];
      bodyText.value = "";
      forceFullCapture.value = true;
      skipTlsVerify.value = false;
    }
  },
  { immediate: true }
);

function addHeader() {
  headers.value.push({ name: "", value: "" });
}

function removeHeader(idx: number) {
  headers.value.splice(idx, 1);
}

function handleSend() {
  if (!url.value.trim()) return;
  emit("send", {
    method: method.value,
    url: url.value.trim(),
    headers: headers.value
      .map((h) => ({ name: h.name.trim(), value: h.value }))
      .filter((h) => h.name.length > 0),
    bodyText: bodyText.value.length > 0 ? bodyText.value : null,
    forceFullCapture: forceFullCapture.value,
    skipTlsVerify: skipTlsVerify.value,
  });
}
</script>

<template>
  <AppModal
    :open="props.open"
    :title="t('proxy.replayModalTitle')"
    max-width="680px"
    @close="emit('close')"
  >
    <div class="space-y-3 text-[13px] max-h-[68vh] overflow-y-auto pr-1">
      <div class="grid grid-cols-[105px_1fr] gap-2">
        <select
          v-model="method"
          class="h-9 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono font-semibold text-[12.5px]"
        >
          <option v-for="m in ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS', 'HEAD']" :key="m" :value="m">
            {{ m }}
          </option>
        </select>
        <input
          v-model="url"
          type="text"
          placeholder="https://api.example.com/v1/..."
          class="h-9 px-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12.5px] outline-none focus:border-[var(--accent)]"
        />
      </div>

      <!-- Headers -->
      <div class="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2">
        <div class="flex items-center justify-between">
          <span class="text-[12.5px] font-semibold">Headers ({{ headers.length }})</span>
          <AppButton size="xs" @click="addHeader">
            <AppIcon name="plus" :size="12" /> {{ t("proxy.addHeader") }}
          </AppButton>
        </div>
        <div class="space-y-1.5 max-h-44 overflow-y-auto pr-1">
          <div
            v-for="(h, idx) in headers"
            :key="idx"
            class="grid grid-cols-[180px_1fr_28px] gap-1.5 items-center"
          >
            <input
              v-model="h.name"
              type="text"
              placeholder="Header"
              class="h-7.5 px-2 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none"
            />
            <input
              v-model="h.value"
              type="text"
              placeholder="Value"
              class="h-7.5 px-2 rounded-lg bg-[var(--bg-surface)] border border-[var(--border-subtle)] font-mono text-[12px] outline-none"
            />
            <button
              type="button"
              class="w-7 h-7 rounded-lg flex items-center justify-center text-[var(--text-muted)] hover:text-[var(--danger)] cursor-pointer"
              @click="removeHeader(idx)"
            >
              <AppIcon name="close" :size="13" />
            </button>
          </div>
        </div>
      </div>

      <!-- Body -->
      <div>
        <label class="block text-[12px] text-[var(--text-muted)] mb-1">{{ t("proxy.reqBody") }}</label>
        <textarea
          v-model="bodyText"
          rows="6"
          placeholder="{ ... }"
          class="w-full p-2.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] font-mono text-[12px] leading-relaxed outline-none focus:border-[var(--accent)]"
        />
      </div>

      <!-- Options -->
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-2">
        <label class="flex items-center justify-between p-2.5 rounded-xl bg-[var(--bg-elevated)] text-[12.5px]">
          <span>{{ t("proxy.forceFullCapture") }}</span>
          <AppSwitch v-model="forceFullCapture" />
        </label>
        <label class="flex items-center justify-between p-2.5 rounded-xl bg-[var(--bg-elevated)] text-[12.5px]">
          <span>{{ t("proxy.optSkipTls") }}</span>
          <AppSwitch v-model="skipTlsVerify" />
        </label>
      </div>
    </div>

    <template #footer>
      <AppButton size="sm" @click="emit('close')">{{ t("common.cancel") }}</AppButton>
      <AppButton
        size="sm"
        variant="primary"
        :disabled="props.sending || !url.trim()"
        @click="handleSend"
      >
        <AppIcon name="send" :size="13" />
        {{ props.sending ? t("proxy.sending") : t("proxy.sendReplay") }}
      </AppButton>
    </template>
  </AppModal>
</template>
