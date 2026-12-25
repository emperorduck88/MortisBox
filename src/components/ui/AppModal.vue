<script setup lang="ts">
import { onBeforeUnmount, onMounted } from "vue";
import AppIcon from "./AppIcon.vue";

const props = withDefaults(
  defineProps<{
    open: boolean;
    title: string;
    widthClass?: string;
    maxWidth?: string;
    zClass?: string;
    closable?: boolean;
  }>(),
  {
    closable: true,
  }
);

const emit = defineEmits<{ close: [] }>();

function onKeyDown(ev: KeyboardEvent) {
  if (ev.key !== "Escape" || ev.defaultPrevented) return;
  if (props.open && props.closable) {
    ev.preventDefault();
    emit("close");
  }
}

onMounted(() => {
  window.addEventListener("keydown", onKeyDown);
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown);
});
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      data-app-modal="true"
      class="fixed inset-0 flex items-center justify-center bg-black/55 backdrop-blur-[3px] p-4"
      :class="zClass || 'z-50'"
      @mousedown.self="closable && emit('close')"
    >
      <div
        class="panel-card w-full overflow-hidden flex flex-col max-h-[88vh]"
        :style="[
          { boxShadow: 'var(--shadow-popover)' },
          maxWidth ? { maxWidth } : undefined,
        ]"
        :class="widthClass || (!maxWidth ? 'max-w-lg' : '')"
      >
        <div
          class="flex items-center justify-between px-5 py-3.5 border-b border-[var(--border-subtle)]"
        >
          <h3 class="text-[15px] font-semibold text-[var(--text-primary)]">
            {{ title }}
          </h3>
          <button
            v-if="closable"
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
