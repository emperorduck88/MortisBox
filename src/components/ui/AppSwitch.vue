<script setup lang="ts">
const modelValue = defineModel<boolean>({ required: true });
defineProps<{ disabled?: boolean }>();
</script>

<template>
  <button
    type="button"
    role="switch"
    :aria-checked="modelValue"
    :disabled="disabled"
    @click="modelValue = !modelValue"
    class="relative inline-flex h-[22px] w-10 shrink-0 cursor-pointer items-center rounded-full transition-colors duration-150 disabled:opacity-45"
    :class="
      modelValue
        ? 'bg-[var(--accent)]'
        : 'bg-[var(--bg-hover)] border border-[var(--border-strong)]'
    "
  >
    <span
      class="inline-block h-4 w-4 rounded-full bg-white shadow-sm transition-transform duration-150"
      :class="modelValue ? 'translate-x-[21px]' : 'translate-x-[2px]'"
    />
  </button>
</template>
