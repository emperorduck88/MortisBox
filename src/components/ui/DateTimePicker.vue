<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useI18n } from "@/i18n";
import AppButton from "./AppButton.vue";

/** Value format: "YYYY-MM-DDTHH:mm" */
const modelValue = defineModel<string>({ required: true });
const { t, isEn } = useI18n();

const open = ref(false);
const containerRef = ref<HTMLDivElement | null>(null);

const viewYear = ref(2026);
const viewMonth = ref(0); // 0..11
const draftYear = ref(2026);
const draftMonth = ref(0);
const draftDay = ref(1);
const draftHour = ref(9);
const draftMinute = ref(0);

const weekdays = computed(() => t("picker.weekdays").split(","));
const HOURS = Array.from({ length: 24 }, (_, i) => i);
const MINUTES = Array.from({ length: 60 }, (_, i) => i);

const pad = (n: number) => String(n).padStart(2, "0");

function parseModelToDraft(val: string) {
  const parsed = val ? new Date(val) : new Date(Date.now() + 30 * 60_000);
  const d = Number.isFinite(parsed.getTime()) ? parsed : new Date();
  draftYear.value = d.getFullYear();
  draftMonth.value = d.getMonth();
  draftDay.value = d.getDate();
  draftHour.value = d.getHours();
  draftMinute.value = d.getMinutes();
  viewYear.value = draftYear.value;
  viewMonth.value = draftMonth.value;
}

const displayText = computed(() => {
  if (!modelValue.value) return t("picker.placeholder");
  return modelValue.value.replace("T", " ");
});

const draftPreview = computed(
  () =>
    `${draftYear.value}-${pad(draftMonth.value + 1)}-${pad(draftDay.value)} ${pad(
      draftHour.value
    )}:${pad(draftMinute.value)}`
);

const calendarCells = computed(() => {
  const firstDay = new Date(viewYear.value, viewMonth.value, 1);
  // Monday = 0 .. Sunday = 6
  const startOffset = (firstDay.getDay() + 6) % 7;
  const daysInMonth = new Date(viewYear.value, viewMonth.value + 1, 0).getDate();
  const prevMonthDays = new Date(viewYear.value, viewMonth.value, 0).getDate();

  const today = new Date();
  const ty = today.getFullYear();
  const tm = today.getMonth();
  const td = today.getDate();

  const cells: Array<{
    key: string;
    year: number;
    month: number;
    day: number;
    inMonth: boolean;
    isToday: boolean;
    isSelected: boolean;
  }> = [];

  for (let i = 0; i < 42; i++) {
    let y = viewYear.value;
    let m = viewMonth.value;
    let d: number;
    let inMonth = true;
    if (i < startOffset) {
      inMonth = false;
      m = viewMonth.value - 1;
      if (m < 0) {
        m = 11;
        y--;
      }
      d = prevMonthDays - startOffset + i + 1;
    } else if (i >= startOffset + daysInMonth) {
      inMonth = false;
      m = viewMonth.value + 1;
      if (m > 11) {
        m = 0;
        y++;
      }
      d = i - startOffset - daysInMonth + 1;
    } else {
      d = i - startOffset + 1;
    }
    cells.push({
      key: `${y}-${m}-${d}`,
      year: y,
      month: m,
      day: d,
      inMonth,
      isToday: y === ty && m === tm && d === td,
      isSelected:
        y === draftYear.value && m === draftMonth.value && d === draftDay.value,
    });
  }
  return cells;
});

function toggleOpen() {
  if (!open.value) {
    parseModelToDraft(modelValue.value);
    open.value = true;
  } else {
    open.value = false;
  }
}

function prevMonth() {
  if (viewMonth.value === 0) {
    viewMonth.value = 11;
    viewYear.value--;
  } else {
    viewMonth.value--;
  }
}

function nextMonth() {
  if (viewMonth.value === 11) {
    viewMonth.value = 0;
    viewYear.value++;
  } else {
    viewMonth.value++;
  }
}

function selectDay(y: number, m: number, d: number) {
  draftYear.value = y;
  draftMonth.value = m;
  draftDay.value = d;
  viewYear.value = y;
  viewMonth.value = m;
}

function applyQuickOffset(minutes: number) {
  const d = new Date(Date.now() + minutes * 60_000);
  draftYear.value = d.getFullYear();
  draftMonth.value = d.getMonth();
  draftDay.value = d.getDate();
  draftHour.value = d.getHours();
  draftMinute.value = d.getMinutes();
  viewYear.value = draftYear.value;
  viewMonth.value = draftMonth.value;
}

function applyTomorrowNine() {
  const d = new Date();
  d.setDate(d.getDate() + 1);
  draftYear.value = d.getFullYear();
  draftMonth.value = d.getMonth();
  draftDay.value = d.getDate();
  draftHour.value = 9;
  draftMinute.value = 0;
  viewYear.value = draftYear.value;
  viewMonth.value = draftMonth.value;
}

function confirmPick() {
  modelValue.value = `${draftYear.value}-${pad(draftMonth.value + 1)}-${pad(
    draftDay.value
  )}T${pad(draftHour.value)}:${pad(draftMinute.value)}`;
  open.value = false;
}

function cancelPick() {
  open.value = false;
}

function onOutsideClick(e: MouseEvent) {
  if (!open.value) return;
  if (containerRef.value && !containerRef.value.contains(e.target as Node)) {
    open.value = false;
  }
}

onMounted(() => {
  window.addEventListener("mousedown", onOutsideClick);
});

onBeforeUnmount(() => {
  window.removeEventListener("mousedown", onOutsideClick);
});
</script>

<template>
  <div ref="containerRef" class="relative inline-block">
    <button
      type="button"
      class="h-8.5 px-3 rounded-[9px] bg-[var(--bg-elevated)] border border-[var(--border-subtle)] hover:border-[var(--border-strong)] text-[13px] font-mono text-[var(--text-primary)] inline-flex items-center gap-2 cursor-pointer transition-colors"
      @click="toggleOpen"
    >
      <span>{{ displayText }}</span>
      <svg
        width="13"
        height="13"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="2"
        class="text-[var(--text-secondary)]"
      >
        <rect x="3" y="4" width="18" height="18" rx="2" />
        <line x1="16" y1="2" x2="16" y2="6" />
        <line x1="8" y1="2" x2="8" y2="6" />
        <line x1="3" y1="10" x2="21" y2="10" />
      </svg>
    </button>

    <!-- Custom dark/light Calendar + Time popover with Confirm button -->
    <div
      v-if="open"
      class="absolute left-0 top-10 z-50 w-[356px] panel-card overflow-hidden"
      style="box-shadow: var(--shadow-popover)"
    >
      <!-- Quick shortcuts -->
      <div
        class="px-3.5 py-2.5 border-b border-[var(--border-subtle)] bg-[var(--bg-elevated)]/60 flex flex-wrap items-center gap-1.5"
      >
        <button
          type="button"
          class="px-2.5 py-1 rounded-md text-[12px] bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
          @click="applyQuickOffset(10)"
        >
          {{ t("picker.plus10m") }}
        </button>
        <button
          type="button"
          class="px-2.5 py-1 rounded-md text-[12px] bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
          @click="applyQuickOffset(30)"
        >
          {{ t("picker.plus30m") }}
        </button>
        <button
          type="button"
          class="px-2.5 py-1 rounded-md text-[12px] bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
          @click="applyQuickOffset(60)"
        >
          {{ t("picker.plus1h") }}
        </button>
        <button
          type="button"
          class="px-2.5 py-1 rounded-md text-[12px] bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
          @click="applyTomorrowNine"
        >
          {{ t("picker.tomorrow9") }}
        </button>
      </div>

      <div class="flex divide-x divide-[var(--border-subtle)]">
        <!-- Left: Month grid -->
        <div class="flex-1 p-3">
          <div class="flex items-center justify-between mb-2.5">
            <button
              type="button"
              class="w-7 h-7 rounded-md hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer text-sm"
              @click="prevMonth"
            >
              ‹
            </button>
            <span class="text-[13.5px] font-semibold text-[var(--text-primary)]">
              {{
                t("picker.yearMonth", {
                  y: viewYear,
                  m: isEn ? pad(viewMonth + 1) : viewMonth + 1,
                })
              }}
            </span>
            <button
              type="button"
              class="w-7 h-7 rounded-md hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer text-sm"
              @click="nextMonth"
            >
              ›
            </button>
          </div>

          <div class="grid grid-cols-7 gap-0.5 text-center text-[11.5px] text-[var(--text-muted)] mb-1.5">
            <span v-for="w in weekdays" :key="w">{{ w }}</span>
          </div>

          <div class="grid grid-cols-7 gap-0.5">
            <button
              v-for="cell in calendarCells"
              :key="cell.key"
              type="button"
              class="h-7 rounded-md text-[12.5px] transition-colors cursor-pointer"
              :class="[
                cell.isSelected
                  ? 'bg-[var(--accent)] text-white font-semibold'
                  : cell.isToday
                  ? 'border border-[var(--accent)] text-[var(--accent)] font-semibold'
                  : cell.inMonth
                  ? 'text-[var(--text-primary)] hover:bg-[var(--bg-hover)]'
                  : 'text-[var(--text-muted)]/45 hover:bg-[var(--bg-hover)]',
              ]"
              @click="selectDay(cell.year, cell.month, cell.day)"
            >
              {{ cell.day }}
            </button>
          </div>
        </div>

        <!-- Right: Hour & Minute columns -->
        <div class="w-26 flex divide-x divide-[var(--border-subtle)] h-[238px]">
          <div class="flex-1 overflow-y-auto p-1 space-y-0.5">
            <div class="text-[11px] text-center text-[var(--text-muted)] pb-1">{{ t("picker.hour") }}</div>
            <button
              v-for="h in HOURS"
              :key="h"
              type="button"
              class="w-full py-1 rounded text-[12px] font-mono cursor-pointer"
              :class="
                draftHour === h
                  ? 'bg-[var(--accent)] text-white font-semibold'
                  : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
              "
              @click="draftHour = h"
            >
              {{ pad(h) }}
            </button>
          </div>

          <div class="flex-1 overflow-y-auto p-1 space-y-0.5">
            <div class="text-[11px] text-center text-[var(--text-muted)] pb-1">{{ t("picker.minute") }}</div>
            <button
              v-for="m in MINUTES"
              :key="m"
              type="button"
              class="w-full py-1 rounded text-[12px] font-mono cursor-pointer"
              :class="
                draftMinute === m
                  ? 'bg-[var(--accent)] text-white font-semibold'
                  : 'text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
              "
              @click="draftMinute = m"
            >
              {{ pad(m) }}
            </button>
          </div>
        </div>
      </div>

      <!-- Footer with preview + bottom-right Confirm button -->
      <div
        class="px-3.5 py-2.5 border-t border-[var(--border-subtle)] bg-[var(--bg-base)]/70 flex items-center justify-between gap-2"
      >
        <span class="text-[12.5px] font-mono text-[var(--text-secondary)]">
          {{ draftPreview }}
        </span>
        <div class="flex items-center gap-1.5">
          <AppButton size="xs" variant="ghost" @click="cancelPick">{{ t("common.cancel") }}</AppButton>
          <AppButton size="xs" variant="primary" @click="confirmPick">{{ t("common.confirm") }}</AppButton>
        </div>
      </div>
    </div>
  </div>
</template>
