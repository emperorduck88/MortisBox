<script setup lang="ts">
import { computed } from "vue";
import { PHOSPHOR_FALLBACK, PHOSPHOR_ICONS } from "./phosphorIcons";

const props = withDefaults(
  defineProps<{
    name: string;
    size?: number;
    filled?: boolean;
    weight?: "regular" | "bold" | "duotone";
  }>(),
  { size: 16, filled: false }
);

const svgBody = computed(() => {
  const glyph = PHOSPHOR_ICONS[props.name] ?? PHOSPHOR_FALLBACK;
  if (props.weight === "duotone" || (props.filled && !props.weight)) {
    return glyph.d;
  }
  if (props.weight === "bold" || (!props.weight && props.size <= 14)) {
    return glyph.b;
  }
  return glyph.r;
});
</script>

<template>
  <svg
    :width="props.size"
    :height="props.size"
    viewBox="0 0 256 256"
    fill="currentColor"
    aria-hidden="true"
    class="shrink-0"
    v-html="svgBody"
  />
</template>
