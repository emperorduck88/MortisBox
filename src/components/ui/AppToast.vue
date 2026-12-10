<script setup lang="ts">
import { useToastStore } from "@/stores/toast";

const toast = useToastStore();
</script>

<template>
  <div
    class="fixed bottom-4 right-4 z-[80] flex flex-col gap-2 pointer-events-none"
  >
    <div
      v-for="item in toast.items"
      :key="item.id"
      class="pointer-events-auto flex items-center gap-2.5 px-3.5 py-2.5 rounded-xl text-[13px] font-medium border bg-[var(--bg-surface)] text-[var(--text-primary)] border-[var(--border-strong)]"
      :class="{
        'toast-pulse-a': item.pulse > 0 && item.pulse % 2 === 1,
        'toast-pulse-b': item.pulse > 0 && item.pulse % 2 === 0,
      }"
      style="box-shadow: var(--shadow-popover)"
    >
      <span
        class="w-2 h-2 rounded-full shrink-0"
        :class="{
          'bg-[var(--accent)]': item.type === 'info',
          'bg-[var(--success)]': item.type === 'success',
          'bg-[var(--warning)]': item.type === 'warning',
          'bg-[var(--danger)]': item.type === 'error',
        }"
      />
      <span>{{ item.text }}</span>
    </div>
  </div>
</template>

<style scoped>
.toast-pulse-a {
  animation: toast-pulse-a 160ms cubic-bezier(0.22, 1, 0.36, 1);
}

.toast-pulse-b {
  animation: toast-pulse-b 160ms cubic-bezier(0.22, 1, 0.36, 1);
}

@keyframes toast-pulse-a {
  0% {
    transform: scale(1);
  }
  45% {
    transform: scale(0.96);
  }
  100% {
    transform: scale(1);
  }
}

@keyframes toast-pulse-b {
  0% {
    transform: scale(1);
  }
  45% {
    transform: scale(0.96);
  }
  100% {
    transform: scale(1);
  }
}
</style>
