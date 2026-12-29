<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { api, safeListen } from "@/api/tauri";
import type { RecordingState } from "@/types/models";

const scroll = new URLSearchParams(location.search).has("scroll");
const paused = ref(false);
let unlisten: (() => void) | null = null;

onMounted(async () => {
  if (scroll) return;
  try {
    const cur = await api.getRecordingState();
    paused.value = cur.paused;
  } catch {
    // ignore in preview
  }
  unlisten = await safeListen<RecordingState>("recording-state", (state) => {
    paused.value = state.paused;
  });
});

onBeforeUnmount(() => {
  unlisten?.();
});
</script>

<template>
  <div
    class="fixed inset-0 pointer-events-none select-none bg-transparent transition-colors duration-150"
    :style="{
      boxShadow: scroll ? 'inset 0 0 0 1.5px var(--accent)' : paused
        ? 'inset 0 0 0 1.5px rgba(245, 158, 11, 0.92)'
        : 'inset 0 0 0 1.5px rgba(239, 68, 68, 0.92)',
    }"
  />
</template>
