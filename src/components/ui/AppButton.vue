<script setup lang="ts">
withDefaults(
  defineProps<{
    variant?: "primary" | "secondary" | "ghost" | "danger";
    size?: "xs" | "sm" | "md";
    disabled?: boolean;
    active?: boolean;
  }>(),
  {
    variant: "secondary",
    size: "sm",
    disabled: false,
    active: false,
  }
);
</script>

<template>
  <button
    type="button"
    :disabled="disabled"
    class="inline-flex items-center justify-center gap-1.5 rounded-[9px] font-medium transition-all duration-150 cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed whitespace-nowrap"
    :class="[
      size === 'xs' && 'px-2.5 py-1 text-[12.5px]',
      size === 'sm' && 'px-3 py-1.5 text-[13px]',
      size === 'md' && 'px-4 py-2 text-[14px]',
      variant === 'primary' &&
        'bg-[var(--accent)] text-white shadow-sm hover:bg-[var(--accent-hover)]',
      variant === 'secondary' &&
        (active
          ? 'bg-[var(--accent-soft)] text-[var(--accent)] border border-[var(--accent)]/40'
          : 'bg-[var(--bg-elevated)] text-[var(--text-primary)] border border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)]'),
      variant === 'ghost' &&
        (active
          ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
          : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'),
      variant === 'danger' &&
        'bg-[var(--danger)]/14 text-[var(--danger)] border border-[var(--danger)]/30 hover:bg-[var(--danger)]/22',
    ]"
  >
    <slot />
  </button>
</template>
