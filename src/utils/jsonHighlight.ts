const MAX_HIGHLIGHT_CHARS = 200_000;

export function escapeHtml(str: string): string {
  return str
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function tryFormatJson(raw: string): { formatted: string; isJson: boolean } {
  const trimmed = raw.trim();
  if (
    !trimmed ||
    trimmed.length > MAX_HIGHLIGHT_CHARS * 2 ||
    (trimmed[0] !== "{" && trimmed[0] !== "[")
  ) {
    return { formatted: raw, isJson: false };
  }
  try {
    const parsed = JSON.parse(trimmed);
    return { formatted: JSON.stringify(parsed, null, 2), isJson: true };
  } catch {
    return { formatted: raw, isJson: false };
  }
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
  // Only replace text outside HTML tags
  return html
    .split(/(<[^>]+>)/g)
    .map((part) =>
      part.startsWith("<")
        ? part
        : part.replace(
            re,
            '<mark class="bg-[var(--warning)]/35 text-[var(--text-primary)] rounded px-0.5">$1</mark>'
          )
    )
    .join("");
}
