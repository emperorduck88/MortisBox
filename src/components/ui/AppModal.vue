<script setup lang="ts">
import AppIcon from "./AppIcon.vue";

defineProps<{
  open: boolean;
  title: string;
  widthClass?: string;
  closable?: boolean;
}>();

const emit = defineEmits<{ close: [] }>();
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/55 backdrop-blur-[3px] p-4"
      @mousedown.self="closable !== false && emit('close')"
    >
      <div
        class="panel-card w-full overflow-hidden flex flex-col max-h-[88vh]"
        style="box-shadow: var(--shadow-popover)"
        :class="widthClass || 'max-w-lg'"
      >
        <div
          class="flex items-center justify-between px-5 py-3.5 border-b border-[var(--border-subtle)]"
        >
          <h3 class="text-[15px] font-semibold text-[var(--text-primary)]">
            {{ title }}
          </h3>
          <button
            v-if="closable !== false"
            type="button"
            class="p-1.5 rounded-lg hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] cursor-pointer transition-colors"
            @click="emit('close')"
          >
            <AppIcon name="close" :size="16" />
          </button>
        </div>
        <div class="p-5 overflow-y-auto flex-1 text-[14px]">
          <slot />
        </div>
        <div
          v-if="$slots.footer"
          class="px-5 py-3.5 border-t border-[var(--border-subtle)] flex justify-end gap-2 bg-[var(--bg-base)]/60"
        >
          <slot name="footer" />
        </div>
      </div>
    </div>
  </Teleport>
</template>
