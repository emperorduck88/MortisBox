<script setup lang="ts">
import { ref, watch } from "vue";
import { useI18n } from "@/i18n";
import {
  detectNestedUrl,
  encodeWithLayers,
  parseUrlSafe,
} from "@/utils/urlCodec";
import AppButton from "@/components/ui/AppButton.vue";
import AppIcon from "@/components/ui/AppIcon.vue";

defineOptions({
  name: "QrUrlEditor",
});

interface QueryParamItem {
  id: number;
  key: string;
  value: string;
  rawKey?: string;
  rawValue?: string;
  keyDirty: boolean;
  valueDirty: boolean;
  hasBadEncoding: boolean;
  expanded: boolean;
}

const props = withDefaults(
  defineProps<{
    modelValue: string;
    depth?: number;
  }>(),
  {
    depth: 0,
  }
);

const emit = defineEmits<{
  "update:modelValue": [value: string];
}>();

const MAX_DEPTH = 5;
const { t } = useI18n();

const urlOrigin = ref("");
const urlPath = ref("");
const urlHash = ref("");
const urlParams = ref<QueryParamItem[]>([]);
const isInvalidUrl = ref(false);

let nextParamId = 1;
let lastEmittedValue: string | null = null;

function getNestedInfo(value: string) {
  if (props.depth >= MAX_DEPTH) return null;
  return detectNestedUrl(value);
}

function parseToForm(raw: string) {
  const text = raw.trim();
  if (!text) {
    isInvalidUrl.value = false;
    urlOrigin.value = "";
    urlPath.value = "";
    urlHash.value = "";
    urlParams.value = [];
    return;
  }

  const parsed = parseUrlSafe(text);
  if (!parsed) {
    isInvalidUrl.value = true;
    return;
  }

  // Preserve expanded state for matching (key, occurrence) pairs
  const prevExpanded = new Map<string, boolean>();
  const prevKeyCount = new Map<string, number>();
  for (const item of urlParams.value) {
    const idx = prevKeyCount.get(item.key) ?? 0;
    prevKeyCount.set(item.key, idx + 1);
    if (item.expanded) {
      prevExpanded.set(`${item.key}#${idx}`, true);
    }
  }

  isInvalidUrl.value = false;
  urlOrigin.value = parsed.origin;
  urlPath.value = parsed.path;
  urlHash.value = parsed.hash;

  const list: QueryParamItem[] = [];
  const nextKeyCount = new Map<string, number>();
  for (const p of parsed.params) {
    const idx = nextKeyCount.get(p.key) ?? 0;
    nextKeyCount.set(p.key, idx + 1);
    const wasExpanded = Boolean(prevExpanded.get(`${p.key}#${idx}`));
    list.push({
      id: nextParamId++,
      key: p.key,
      value: p.value,
      rawKey: p.rawKey,
      rawValue: p.rawValue,
      keyDirty: false,
      valueDirty: false,
      hasBadEncoding: p.hasBadEncoding,
      expanded: wasExpanded && getNestedInfo(p.value) !== null,
    });
  }
  urlParams.value = list;
}

function syncFormToModel() {
  const originRaw = urlOrigin.value.trim();
  const pathRaw = urlPath.value.trim();
  const hashRaw = urlHash.value.trim();
  const activeParams = urlParams.value.filter((p) => p.key !== "" || p.value !== "");

  if (!originRaw && !pathRaw && !hashRaw && activeParams.length === 0) {
    isInvalidUrl.value = false;
    lastEmittedValue = "";
    emit("update:modelValue", "");
    return;
  }

  let base = originRaw.replace(/\/+$/, "");
  if (base && !/^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(base)) {
    base = `https://${base}`;
  }

  let path = pathRaw;
  if (path && base && !path.startsWith("/")) {
    path = `/${path}`;
  }

  let query = "";
  if (activeParams.length > 0) {
    const parts = activeParams.map((item) => {
      const k =
        !item.keyDirty && item.rawKey !== undefined
          ? item.rawKey
          : encodeURIComponent(item.key);
      const v =
        !item.valueDirty && item.rawValue !== undefined
          ? item.rawValue
          : encodeURIComponent(item.value);
      return `${k}=${v}`;
    });
    query = `?${parts.join("&")}`;
  }

  const hash = hashRaw ? (hashRaw.startsWith("#") ? hashRaw : `#${hashRaw}`) : "";
  const nextUrl = `${base}${path}${query}${hash}`;

  isInvalidUrl.value = false;
  lastEmittedValue = nextUrl;
  emit("update:modelValue", nextUrl);
}

function addParam() {
  urlParams.value.push({
    id: nextParamId++,
    key: "",
    value: "",
    keyDirty: true,
    valueDirty: true,
    hasBadEncoding: false,
    expanded: false,
  });
}

function removeParam(id: number) {
  urlParams.value = urlParams.value.filter((item) => item.id !== id);
  syncFormToModel();
}

function onParamKeyInput(item: QueryParamItem) {
  item.keyDirty = true;
  syncFormToModel();
}

function onParamValueInput(item: QueryParamItem) {
  item.valueDirty = true;
  item.hasBadEncoding = false;
  if (item.expanded && !getNestedInfo(item.value)) {
    item.expanded = false;
  }
  syncFormToModel();
}

function onNestedUpdate(item: QueryParamItem, nextVal: string, extraLayers: number) {
  item.value = encodeWithLayers(nextVal, extraLayers);
  item.valueDirty = true;
  item.hasBadEncoding = false;
  syncFormToModel();
}

function toggleNested(item: QueryParamItem) {
  if (!getNestedInfo(item.value)) {
    item.expanded = false;
    return;
  }
  item.expanded = !item.expanded;
}

watch(
  () => props.modelValue,
  (val) => {
    if (lastEmittedValue !== null && val === lastEmittedValue) {
      lastEmittedValue = null;
      return;
    }
    lastEmittedValue = null;
    parseToForm(val);
  },
  { immediate: true }
);
</script>

<template>
  <div class="flex flex-col gap-3 min-w-0">
    <div
      v-if="isInvalidUrl"
      class="flex-1 flex flex-col items-center justify-center text-center gap-2 py-8 px-4 text-[var(--text-muted)]"
    >
      <AppIcon name="link" :size="26" class="opacity-40" />
      <p class="text-[12.5px] max-w-xs leading-relaxed">
        {{ t("qr.invalidUrlHint") }}
      </p>
    </div>

    <template v-else>
      <!-- Base URL fields -->
      <div class="space-y-1.5">
        <div class="grid grid-cols-[72px_1fr] items-center gap-2">
          <label class="text-[11.5px] text-[var(--text-secondary)] truncate">
            {{ t("qr.origin") }}
          </label>
          <input
            v-model="urlOrigin"
            type="text"
            :placeholder="t('qr.originPlaceholder')"
            class="h-7.5 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)] text-[12px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-muted)] selectable min-w-0"
            @input="syncFormToModel"
          />
        </div>

        <div class="grid grid-cols-[72px_1fr] items-center gap-2">
          <label class="text-[11.5px] text-[var(--text-secondary)] truncate">
            {{ t("qr.path") }}
          </label>
          <input
            v-model="urlPath"
            type="text"
            :placeholder="t('qr.pathPlaceholder')"
            class="h-7.5 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)] text-[12px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-muted)] selectable min-w-0"
            @input="syncFormToModel"
          />
        </div>

        <div class="grid grid-cols-[72px_1fr] items-center gap-2">
          <label class="text-[11.5px] text-[var(--text-secondary)] truncate">
            {{ t("qr.hash") }}
          </label>
          <input
            v-model="urlHash"
            type="text"
            :placeholder="t('qr.hashPlaceholder')"
            class="h-7.5 px-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)] text-[12px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-muted)] selectable min-w-0"
            @input="syncFormToModel"
          />
        </div>
      </div>

      <!-- Query parameters -->
      <div class="flex flex-col gap-1.5 min-w-0">
        <div class="flex items-center justify-between pt-1.5 border-t border-[var(--border-subtle)]">
          <span class="text-[11.5px] font-medium text-[var(--text-secondary)]">
            {{ t("qr.queryParams") }}
            <span v-if="urlParams.length > 0" class="font-mono text-[var(--text-muted)] ml-0.5">
              ({{ urlParams.length }})
            </span>
          </span>
          <AppButton size="xs" variant="ghost" @click="addParam">
            <AppIcon name="plus" :size="12" /> {{ t("qr.addParam") }}
          </AppButton>
        </div>

        <div
          v-if="urlParams.length === 0"
          class="py-3.5 text-center text-[11.5px] text-[var(--text-muted)] rounded-lg border border-dashed border-[var(--border-subtle)]"
        >
          {{ t("qr.noParams") }}
        </div>

        <div v-else class="space-y-1.5">
          <div class="grid grid-cols-[minmax(0,0.9fr)_minmax(0,1fr)_auto] gap-1.5 px-0.5 text-[11px] text-[var(--text-muted)]">
            <span>{{ t("qr.paramKey") }}</span>
            <span>{{ t("qr.paramValue") }}</span>
            <span class="w-7" />
          </div>

          <div
            v-for="item in urlParams"
            :key="item.id"
            class="space-y-1.5"
          >
            <div class="grid grid-cols-[minmax(0,0.9fr)_minmax(0,1fr)_auto] items-center gap-1.5">
              <input
                v-model="item.key"
                type="text"
                :placeholder="t('qr.paramKey')"
                class="h-7.5 px-2 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] outline-none focus:border-[var(--accent)] text-[12px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-muted)] selectable min-w-0"
                @input="onParamKeyInput(item)"
              />
              <input
                v-model="item.value"
                type="text"
                :placeholder="t('qr.paramValue')"
                :title="item.hasBadEncoding ? t('qr.badEncodingHint') : undefined"
                class="h-7.5 px-2 rounded-lg bg-[var(--bg-elevated)] border outline-none focus:border-[var(--accent)] text-[12px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-muted)] selectable min-w-0"
                :class="
                  item.hasBadEncoding
                    ? 'border-amber-500/70 bg-amber-500/5'
                    : 'border-[var(--border-subtle)]'
                "
                @input="onParamValueInput(item)"
              />
              <div class="flex items-center gap-1 shrink-0">
                <button
                  v-if="getNestedInfo(item.value)"
                  type="button"
                  class="h-7 px-2 rounded-lg text-[11px] font-medium border transition-colors cursor-pointer whitespace-nowrap"
                  :class="
                    item.expanded
                      ? 'bg-[var(--accent-soft)] text-[var(--accent)] border-[var(--accent)]/40'
                      : 'bg-[var(--bg-elevated)] text-[var(--accent)] border-[var(--border-subtle)] hover:bg-[var(--accent-soft)] hover:border-[var(--accent)]/35'
                  "
                  @click="toggleNested(item)"
                >
                  {{ item.expanded ? t("qr.collapseNested") : t("qr.parseNested") }}
                </button>
                <button
                  type="button"
                  :title="t('qr.removeParam')"
                  class="w-7 h-7 flex items-center justify-center rounded-lg text-[var(--text-muted)] hover:text-[var(--danger)] hover:bg-[var(--danger)]/10 transition-colors cursor-pointer"
                  @click="removeParam(item.id)"
                >
                  <AppIcon name="close" :size="13" />
                </button>
              </div>
            </div>

            <!-- Inline Nested URL Editor Card -->
            <div
              v-if="item.expanded && getNestedInfo(item.value)"
              class="ml-2.5 pl-3 pr-2 py-2.5 rounded-r-xl border-l-2 border-[var(--accent)]/45 bg-[var(--bg-elevated)]/45"
            >
              <QrUrlEditor
                :model-value="getNestedInfo(item.value)!.decodedUrl"
                :depth="depth + 1"
                @update:model-value="
                  (val) =>
                    onNestedUpdate(item, val, getNestedInfo(item.value)?.extraEncodeLayers ?? 0)
                "
              />
            </div>
          </div>
        </div>
      </div>
    </template>
  </div>
</template>
