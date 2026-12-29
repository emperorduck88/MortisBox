<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, safeListen, type ScrollProgress } from "@/api/tauri";
import { useI18n } from "@/i18n";
import AppIcon from "@/components/ui/AppIcon.vue";

const { t } = useI18n();
const progress = ref<ScrollProgress>();
const preview = ref("");
const viewport = computed(() => {
  const p = progress.value;
  if (!p || p.viewportTop == null || p.height <= 0) return null;
  return {
    top: (p.viewportTop / p.height) * 100 + "%",
    height: (p.viewportHeight / p.height) * 100 + "%",
  };
});
const busy = ref(false);
const error = ref("");
const hint = computed(() => {
  if (busy.value) return t("scroll.export");
  if (error.value) return t("scroll.retry");
  if (!progress.value) return t("common.loading");
  if (progress.value.status === "lost") return t("scroll.lost");
  if (progress.value.status === "limit") return t("scroll.limit");
  const { viewportTop, viewportHeight, height } = progress.value;
  if (viewportTop != null && viewportTop + viewportHeight < height) return t("scroll.return");
  return t("scroll.ready");
});

let timer = 0;
let pending: Promise<void> | undefined;
let disposed = false;
let unlisten: (() => void) | undefined;

function update(result: ScrollProgress | null) {
  if (!result) return;
  progress.value = result;
  if (result.preview) preview.value = "data:image/png;base64," + result.preview;
}

function poll() {
  if (disposed || busy.value || error.value || progress.value?.status === "limit") return;
  const start = performance.now();
  pending = api.pollScrollCapture().then(update).catch((err) => {
    error.value = String(err);
  }).finally(() => {
    if (!disposed && !busy.value && !error.value) {
      timer = window.setTimeout(poll, Math.max(16, (progress.value ? 80 : 32) - (performance.now() - start)));
    }
  });
}

async function action(kind: "copy" | "edit") {
  if (busy.value || disposed) return;
  busy.value = true;
  clearTimeout(timer);
  await pending;
  try {
    if (error.value) {
      error.value = "";
      update(await api.pollScrollCapture());
    } else if (progress.value) {
      if (kind === "copy") await api.copyScrollCapture();
      else await api.editScrollCapture();
      await getCurrentWindow().close();
      disposed = true;
    }
  } catch (err) {
    error.value = String(err);
  } finally {
    busy.value = false;
    if (!disposed) timer = window.setTimeout(poll, 0);
  }
}

function close() {
  if (!busy.value) void getCurrentWindow().close();
}

function keydown(e: KeyboardEvent) {
  if (busy.value || e.isComposing) return;
  if (e.key === "Escape") close();
  else if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) void action("edit");
  else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c") {
    e.preventDefault();
    void action("copy");
  }
}

onMounted(async () => {
  window.addEventListener("keydown", keydown);
  timer = window.setTimeout(poll, 80);
  unlisten = await safeListen("scroll-capture-finish", () => {
    void action("edit");
  });
  if (disposed) unlisten();
});
onBeforeUnmount(() => {
  disposed = true;
  clearTimeout(timer);
  unlisten?.();
  window.removeEventListener("keydown", keydown);
});
</script>

<template>
  <main :class="{ warn: error || progress?.status === 'lost' }">
    <button class="thumbnail" :title="error || t('scroll.preview')"
      :disabled="busy || (!progress && !error)" @click="action('edit')">
      <div class="sheet">
        <div v-if="preview && progress" class="overview" :style="{ '--ratio': progress.width / progress.height }">
          <img :src="preview" draggable="false" alt="" />
          <div v-if="viewport" class="viewport" :style="viewport" />
        </div>
      </div>
      <span>{{ hint }}</span>
    </button>
    <button class="close" :title="t('common.close')" :disabled="busy" @click="close">
      <AppIcon name="close" :size="15" />
    </button>
  </main>
</template>

<style scoped>
main {
  position: relative;
  height: 100vh;
  padding: 3px;
  border-radius: 12px;
  color: white;
  background: #17191ff7;
  border: 1px solid #ffffff38;
  overflow: hidden;
}
.thumbnail {
  display: grid;
  grid-template-rows: minmax(0, 1fr) 28px;
  width: 100%;
  height: 100%;
  cursor: pointer;
}
.sheet { container-type: size; display: grid; place-items: center; overflow: hidden; border-radius: 8px; }
.overview {
  position: relative;
  width: min(100cqw, calc(100cqh * var(--ratio)));
  aspect-ratio: var(--ratio);
  overflow: hidden;
}
.overview img { display: block; width: 100%; height: 100%; pointer-events: none; }
.viewport {
  position: absolute;
  inset-inline: 0;
  outline: 2px solid #44baff;
  outline-offset: -2px;
  box-shadow: 0 0 0 200vh #10182840;
  pointer-events: none;
}
.thumbnail span { font-size: 12px; line-height: 28px; }
.warn span { color: #ffcb77; }
.close {
  position: absolute;
  top: 9px;
  right: 9px;
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  cursor: pointer;
  background: #12151eed;
  border: 1px solid #ffffff30;
  border-radius: 8px;
  opacity: 0;
  transition: opacity .12s;
}
main:hover .close, main:focus-within .close { opacity: 1; }
.close:hover { background: #c43d48; }
</style>
