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
