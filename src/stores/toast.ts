import { defineStore } from "pinia";
import { ref } from "vue";

export interface ToastMessage {
  id: number;
  key: string;
  text: string;
  type: "info" | "success" | "warning" | "error";
  pulse: number;
}

export const useToastStore = defineStore("toast", () => {
  const items = ref<ToastMessage[]>([]);
  const timers = new Map<number, number>();
  let seq = 1;

  function scheduleDismiss(id: number, durationMs: number) {
    const prevTimer = timers.get(id);
    if (prevTimer !== undefined) {
      window.clearTimeout(prevTimer);
    }
    const timer = window.setTimeout(() => {
      timers.delete(id);
      items.value = items.value.filter((t) => t.id !== id);
    }, durationMs);
    timers.set(id, timer);
  }

  function show(
    text: string,
    type: ToastMessage["type"] = "info",
    durationMs = 2600,
    key?: string
  ) {
    const dedupeKey = key ?? `${type}:${text}`;
    const existing = items.value.find((t) => t.key === dedupeKey);
    if (existing) {
      existing.text = text;
      existing.type = type;
      existing.pulse += 1;
      scheduleDismiss(existing.id, durationMs);
      return existing.id;
    }

    const id = seq++;
    items.value.push({ id, key: dedupeKey, text, type, pulse: 0 });
    scheduleDismiss(id, durationMs);
    return id;
  }

  return {
    items,
    show,
    info: (text: string, key?: string) => show(text, "info", 2600, key),
    success: (text: string, key?: string) => show(text, "success", 2600, key),
    warning: (text: string, key?: string) => show(text, "warning", 3500, key),
    error: (text: string, key?: string) => show(text, "error", 4000, key),
  };
});
