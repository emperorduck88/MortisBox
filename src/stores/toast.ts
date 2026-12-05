import { defineStore } from "pinia";
import { ref } from "vue";

export interface ToastMessage {
  id: number;
  text: string;
  type: "info" | "success" | "warning" | "error";
}

export const useToastStore = defineStore("toast", () => {
  const items = ref<ToastMessage[]>([]);
  let seq = 1;

  function show(
    text: string,
    type: ToastMessage["type"] = "info",
    durationMs = 2600
  ) {
    const id = seq++;
    items.value.push({ id, text, type });
    window.setTimeout(() => {
      items.value = items.value.filter((t) => t.id !== id);
    }, durationMs);
  }

  return {
    items,
    show,
    info: (text: string) => show(text, "info"),
    success: (text: string) => show(text, "success"),
    warning: (text: string) => show(text, "warning", 3500),
    error: (text: string) => show(text, "error", 4000),
  };
});
