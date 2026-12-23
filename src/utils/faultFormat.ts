import type { ProxyFaultConfig, ProxyRuleFault } from "@/types/models";

export const MAX_FAULT_DELAY_SEC = 60;
export const MAX_FAULT_TIMEOUT_SEC = 120;
export const DEFAULT_FAULT_TIMEOUT_SEC = 30;
export const DEFAULT_FAULT_STATUS = 503;

/**
 * Filter live typing for a seconds field so users can type `0`, `0.05`, `1.25`, `1.`
 * cleanly while limiting to digits, one decimal point, and at most 2 decimal places.
 */
export function sanitizeSecondsTyping(raw: string): string {
  const cleaned = raw.replace(/[^\d.]/g, "");
  const dotIdx = cleaned.indexOf(".");
  if (dotIdx < 0) {
    return cleaned;
  }
  const intPart = cleaned.slice(0, dotIdx);
  const fracPart = cleaned.slice(dotIdx + 1).replace(/\./g, "").slice(0, 2);
  return `${intPart || "0"}.${fracPart}`;
}

/**
 * Parse a seconds string into a number clamped to `0..=maxSec` and rounded to 2 decimal places.
 */
export function parseSecondsInput(raw: string, maxSec = MAX_FAULT_DELAY_SEC): number {
  const trimmed = raw.trim();
  if (!trimmed) return 0;
  const num = Number(trimmed);
  if (!Number.isFinite(num) || num <= 0) return 0;
  const clamped = Math.min(num, maxSec);
  return Math.round(clamped * 100) / 100;
}

/**
 * Format a numeric seconds value for display inside a text input.
 */
export function formatSecondsInput(val: number | undefined | null): string {
  if (!val || !Number.isFinite(val) || val <= 0) return "";
  const rounded = Math.round(val * 100) / 100;
  return Number(rounded.toFixed(2)).toString();
}

export function formatSecondsLabel(val: number): string {
  const rounded = Math.round(val * 100) / 100;
  return `${Number(rounded.toFixed(2)).toString()}s`;
}

export function formatDelayMsLabel(ms: number): string {
  if (!ms || ms <= 0) return "0s";
  const sec = Math.round((ms / 1000) * 100) / 100;
  return `${Number(sec.toFixed(2)).toString()}s`;
}

export function createDefaultRuleFault(): ProxyRuleFault {
  return {
    enabled: false,
    delaySec: 0,
    errorEnabled: false,
    errorRatePct: 100,
    errorMode: "status",
    errorStatus: DEFAULT_FAULT_STATUS,
    errorBody: "",
    timeoutSec: DEFAULT_FAULT_TIMEOUT_SEC,
  };
}

export function createDefaultGlobalFault(): ProxyFaultConfig {
  return {
    enabled: false,
    delaySec: 0,
    errorEnabled: false,
    errorRatePct: 100,
    errorMode: "status",
    errorStatus: DEFAULT_FAULT_STATUS,
    errorBody: "",
    timeoutSec: DEFAULT_FAULT_TIMEOUT_SEC,
    bypassLocalhost: true,
    bypassOptions: true,
    applyToMock: false,
  };
}

export function describeFaultBrief(
  fault: Pick<
    ProxyRuleFault,
    "delaySec" | "errorEnabled" | "errorRatePct" | "errorMode" | "errorStatus" | "timeoutSec"
  >,
  labels: { timeout: string; reset: string }
): string {
  const parts: string[] = [];
  if (fault.delaySec > 0) {
    parts.push(formatSecondsLabel(fault.delaySec));
  }
  if (fault.errorEnabled && fault.errorRatePct > 0) {
    const rate = `${Math.round(fault.errorRatePct)}%`;
    if (fault.errorMode === "timeout") {
      parts.push(`${rate} ${labels.timeout}`);
    } else if (fault.errorMode === "reset") {
      parts.push(`${rate} ${labels.reset}`);
    } else {
      parts.push(`${rate} ${fault.errorStatus || DEFAULT_FAULT_STATUS}`);
    }
  }
  return parts.join(" · ");
}

export function formatInjectedFaultLabel(
  raw: string | null | undefined,
  labels: { timeout: string; reset: string }
): string {
  if (!raw) return "";
  if (raw === "timeout") return labels.timeout;
  if (raw === "reset") return labels.reset;
  if (raw.startsWith("status=")) return raw.slice(7);
  return raw;
}
