<script setup lang="ts">
import { useToastStore } from "@/stores/toast";

const toast = useToastStore();
</script>

<template>
  <div
    class="fixed bottom-4 right-4 z-[100] flex flex-col gap-2 pointer-events-none"
  >
    <div
      v-for="item in toast.items"
      :key="item.id"
      class="toast-card pointer-events-auto relative flex items-center gap-2.5 px-3.5 py-2.5 rounded-xl text-[13px] font-medium border bg-[var(--bg-surface)] text-[var(--text-primary)] border-[var(--border-strong)]"
      :class="{
        'toast-pulse-a': item.pulse > 0 && item.pulse % 2 === 1,
        'toast-pulse-b': item.pulse > 0 && item.pulse % 2 === 0,
      }"
      :style="{
        boxShadow: 'var(--shadow-popover)',
        '--toast-glow':
          item.type === 'success'
            ? 'var(--success)'
            : item.type === 'warning'
              ? 'var(--warning)'
              : item.type === 'error'
                ? 'var(--danger)'
                : 'var(--accent)',
      }"
    >
      <span
        v-if="item.pulse > 0"
        :key="item.pulse"
        class="toast-border-ring"
        aria-hidden="true"
      >
        <span class="toast-border-beam" />
      </span>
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
  animation: toast-pulse-a 220ms cubic-bezier(0.22, 1, 0.36, 1);
}

.toast-pulse-b {
  animation: toast-pulse-b 220ms cubic-bezier(0.22, 1, 0.36, 1);
}

.toast-border-ring {
  position: absolute;
  inset: -1px;
  border-radius: inherit;
  padding: 2px;
  overflow: hidden;
  pointer-events: none;
  -webkit-mask:
    linear-gradient(#fff 0 0) content-box,
    linear-gradient(#fff 0 0);
  -webkit-mask-composite: xor;
  mask:
    linear-gradient(#fff 0 0) content-box,
    linear-gradient(#fff 0 0);
  mask-composite: exclude;
  animation: toast-ring-fade 560ms ease-out forwards;
}

.toast-border-beam {
  position: absolute;
  left: 50%;
  top: 50%;
  width: max(160%, 380px);
  aspect-ratio: 1 / 1;
  background: conic-gradient(
    from 0deg,
    transparent 0deg 220deg,
    var(--toast-glow) 320deg,
    rgba(255, 255, 255, 0.95) 348deg,
    transparent 360deg
  );
  transform: translate(-50%, -50%) rotate(0deg);
  animation: toast-beam-spin 560ms cubic-bezier(0.25, 0.85, 0.35, 1) forwards;
}

@keyframes toast-beam-spin {
  0% {
    transform: translate(-50%, -50%) rotate(-90deg);
  }
  100% {
    transform: translate(-50%, -50%) rotate(270deg);
  }
}

@keyframes toast-ring-fade {
  0% {
    opacity: 0;
  }
  14% {
    opacity: 1;
  }
  78% {
    opacity: 0.95;
  }
  100% {
    opacity: 0;
  }
}

@keyframes toast-pulse-a {
  0% {
    transform: scale(1);
  }
  40% {
    transform: scale(0.97);
  }
  100% {
    transform: scale(1);
  }
}

@keyframes toast-pulse-b {
  0% {
    transform: scale(1);
  }
  40% {
    transform: scale(0.97);
  }
  100% {
    transform: scale(1);
  }
}
</style>
