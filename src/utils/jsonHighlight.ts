const MAX_HIGHLIGHT_CHARS = 200_000;
const MAX_NESTED_DEPTH = 6;

export function escapeHtml(str: string): string {
  return str
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function tryParseJsonString(val: string): unknown | undefined {
  const t = val.trim();
  if (t.length < 2) return undefined;
  const first = t[0];
  const last = t[t.length - 1];
  if (!((first === "{" && last === "}") || (first === "[" && last === "]"))) {
    return undefined;
  }
  try {
    return JSON.parse(t);
  } catch {
    return undefined;
  }
}

/**
 * Recursively parses JSON strings embedded inside JSON object/array fields
 * (e.g. `{"payload": "{\"id\":1}"}` or Google batchexecute `f.req`).
 */
function deepExpandNestedJson(value: unknown, depth = 0): { value: unknown; expanded: boolean } {
  if (depth >= MAX_NESTED_DEPTH) {
    return { value, expanded: false };
  }
  if (typeof value === "string") {
    const parsed = tryParseJsonString(value);
    if (parsed !== undefined) {
      const inner = deepExpandNestedJson(parsed, depth + 1);
      return { value: inner.value, expanded: true };
    }
    return { value, expanded: false };
  }
  if (Array.isArray(value)) {
    let any = false;
    const out = value.map((item) => {
      const res = deepExpandNestedJson(item, depth + 1);
      if (res.expanded) any = true;
      return res.value;
    });
    return { value: out, expanded: any };
  }
  if (value && typeof value === "object") {
    let any = false;
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      const res = deepExpandNestedJson(v, depth + 1);
      if (res.expanded) any = true;
      out[k] = res.value;
    }
    return { value: out, expanded: any };
  }
  return { value, expanded: false };
}

function looksLikeFormUrlEncoded(raw: string, contentType: string): boolean {
  const ct = (contentType || "").toLowerCase();
  if (ct.includes("application/x-www-form-urlencoded")) return true;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.includes("\n") || trimmed[0] === "{" || trimmed[0] === "[" || trimmed[0] === "<") {
    return false;
  }
  return trimmed.includes("=") && (trimmed.includes("&") || /%[0-9a-fA-F]{2}/.test(trimmed));
}

function parseFormUrlEncoded(raw: string): Record<string, unknown> | null {
  try {
    const params = new URLSearchParams(raw.trim());
    const obj: Record<string, unknown> = {};
    let count = 0;
    for (const [k, v] of params.entries()) {
      if (!k && !v) continue;
      count += 1;
      if (k in obj) {
        const prev = obj[k];
        if (Array.isArray(prev)) prev.push(v);
        else obj[k] = [prev, v];
      } else {
        obj[k] = v;
      }
    }
    return count > 0 ? obj : null;
  } catch {
    return null;
  }
}

export interface FormatBodyResult {
  formatted: string;
  isJson: boolean;
  hasNestedExpanded: boolean;
  decodedForm: boolean;
}

export function tryFormatJson(raw: string): { formatted: string; isJson: boolean } {
  const res = tryFormatBody(raw, "", false);
  return { formatted: res.formatted, isJson: res.isJson };
}

export function tryFormatBody(
  raw: string,
  contentType = "",
  expandNested = true
): FormatBodyResult {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > MAX_HIGHLIGHT_CHARS * 2) {
    return { formatted: raw, isJson: false, hasNestedExpanded: false, decodedForm: false };
  }

  // 1. Direct JSON object/array
  const direct = tryParseJsonString(trimmed);
  if (direct !== undefined) {
    if (expandNested) {
      const expanded = deepExpandNestedJson(direct, 0);
      return {
        formatted: JSON.stringify(expanded.value, null, 2),
        isJson: true,
        hasNestedExpanded: expanded.expanded,
        decodedForm: false,
      };
    }
    return {
      formatted: JSON.stringify(direct, null, 2),
      isJson: true,
      hasNestedExpanded: false,
      decodedForm: false,
    };
  }

  // 2. URL-encoded form body (e.g. f.req=%5B%5B...&at=...)
  if (looksLikeFormUrlEncoded(trimmed, contentType)) {
    const formObj = parseFormUrlEncoded(trimmed);
    if (formObj) {
      if (expandNested) {
        const expanded = deepExpandNestedJson(formObj, 0);
        return {
          formatted: JSON.stringify(expanded.value, null, 2),
          isJson: true,
          hasNestedExpanded: expanded.expanded,
          decodedForm: true,
        };
      }
      return {
        formatted: JSON.stringify(formObj, null, 2),
        isJson: true,
        hasNestedExpanded: false,
        decodedForm: true,
      };
    }
  }

  return { formatted: raw, isJson: false, hasNestedExpanded: false, decodedForm: false };
}

export function highlightJsonHtml(formatted: string, searchQuery = ""): string {
  if (formatted.length > MAX_HIGHLIGHT_CHARS) {
    return highlightPlainSearch(formatted, searchQuery);
  }
  const escaped = escapeHtml(formatted);
  const tokenRegex =
    /(&quot;(?:\\u[a-fA-F0-9]{4}|\\[^u]|[^\\&]|&(?!quot;))*&quot;(\s*:)?|\b(?:true|false|null)\b|-?\d+(?:\.\d*)?(?:[eE][+-]?\d+)?)/g;

  const colored = escaped.replace(tokenRegex, (match, _group, colon) => {
    if (match.startsWith("&quot;")) {
      if (colon) {
        return `<span class="text-[var(--accent)] font-medium">${match}</span>`;
      }
      return `<span class="text-[var(--success)]">${match}</span>`;
    }
    if (match === "true" || match === "false") {
      return `<span class="text-[var(--warning)] font-medium">${match}</span>`;
    }
    if (match === "null") {
      return `<span class="text-[var(--text-muted)] italic">${match}</span>`;
    }
    return `<span class="text-[var(--warning)]">${match}</span>`;
  });

  if (!searchQuery.trim()) return colored;
  return applySearchMarkToHtml(colored, searchQuery.trim());
}

export function highlightPlainSearch(text: string, searchQuery = ""): string {
  const escaped = escapeHtml(text);
  if (!searchQuery.trim()) return escaped;
  return applySearchMarkToHtml(escaped, searchQuery.trim());
}

function applySearchMarkToHtml(html: string, query: string): string {
  const qEsc = escapeHtml(query).replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  if (!qEsc) return html;
  const re = new RegExp(`(${qEsc})`, "gi");
  return html
    .split(/(<[^>]+>)/g)
    .map((part) =>
      part.startsWith("<")
        ? part
        : part.replace(
            re,
            '<mark class="proxy-find-hit">$1</mark>'
          )
    )
    .join("");
}
