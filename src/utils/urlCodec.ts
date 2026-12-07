export interface ParsedQueryParam {
  key: string;
  value: string;
  rawKey: string;
  rawValue: string;
  hasBadEncoding: boolean;
}

export interface ParsedUrlResult {
  origin: string;
  path: string;
  hash: string;
  hadScheme: boolean;
  params: ParsedQueryParam[];
}

const utf8FatalDecoder = new TextDecoder("utf-8", { fatal: true });

function isControlCharCode(code: number): boolean {
  return (
    (code >= 0x00 && code <= 0x08) ||
    code === 0x0b ||
    code === 0x0c ||
    (code >= 0x0e && code <= 0x1f) ||
    code === 0x7f
  );
}

function isHexChar(ch: string): boolean {
  const c = ch.charCodeAt(0);
  return (
    (c >= 48 && c <= 57) || // 0-9
    (c >= 65 && c <= 70) || // A-F
    (c >= 97 && c <= 102) // a-f
  );
}

/**
 * Safely decodes percent-encoded strings without throwing or producing U+FFFD
 * or invisible ASCII control characters. Invalid or control-char `%XX` sequences
 * are preserved literally and flagged via `hasBadEncoding`.
 */
export function safeDecodePercent(
  raw: string,
  plusAsSpace = false
): { text: string; hasBadEncoding: boolean } {
  let out = "";
  let hasBadEncoding = false;
  let i = 0;

  while (i < raw.length) {
    const ch = raw[i];
    if (plusAsSpace && ch === "+") {
      out += " ";
      i += 1;
      continue;
    }

    if (ch !== "%") {
      if (isControlCharCode(ch.charCodeAt(0))) {
        hasBadEncoding = true;
      }
      out += ch;
      i += 1;
      continue;
    }

    // Collect consecutive valid %HH tokens
    const bytes: number[] = [];
    const tokens: string[] = [];
    let j = i;
    while (j + 2 < raw.length && raw[j] === "%" && isHexChar(raw[j + 1]) && isHexChar(raw[j + 2])) {
      const token = raw.slice(j, j + 3);
      tokens.push(token);
      bytes.push(parseInt(token.slice(1), 16));
      j += 3;
    }

    if (bytes.length === 0) {
      // Dangling or invalid % sequence (e.g. "%2", "%ZZ", trailing "%")
      out += "%";
      hasBadEncoding = true;
      i += 1;
      continue;
    }

    let k = 0;
    while (k < bytes.length) {
      const b0 = bytes[k];
      if (b0 < 0x80) {
        if (isControlCharCode(b0)) {
          out += tokens[k];
          hasBadEncoding = true;
        } else {
          out += String.fromCharCode(b0);
        }
        k += 1;
        continue;
      }

      let seqLen = 0;
      if (b0 >= 0xc2 && b0 <= 0xdf) seqLen = 2;
      else if (b0 >= 0xe0 && b0 <= 0xef) seqLen = 3;
      else if (b0 >= 0xf0 && b0 <= 0xf4) seqLen = 4;

      if (seqLen > 0 && k + seqLen <= bytes.length) {
        try {
          const decoded = utf8FatalDecoder.decode(new Uint8Array(bytes.slice(k, k + seqLen)));
          out += decoded;
          k += seqLen;
          continue;
        } catch {
          // Fall through to preserve raw byte
        }
      }

      out += tokens[k];
      hasBadEncoding = true;
      k += 1;
    }

    i = j;
  }

  return { text: out, hasBadEncoding };
}

const SCHEME_RE = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//;
const SCHEMELESS_HOST_RE =
  /^(?:localhost|(?:[a-zA-Z0-9-]+\.)+[a-zA-Z]{2,}|(?:\d{1,3}\.){3}\d{1,3})(?::\d{1,5})?(?:[/?#].*)?$/;

export function normalizeUrlCandidate(
  raw: string
): { normalized: string; hadScheme: boolean } | null {
  const text = raw.trim();
  if (!text || /\s/.test(text)) return null;

  if (SCHEME_RE.test(text)) {
    return { normalized: text, hadScheme: true };
  }
  if (SCHEMELESS_HOST_RE.test(text)) {
    return { normalized: `https://${text}`, hadScheme: false };
  }
  return null;
}

export function parseUrlSafe(raw: string): ParsedUrlResult | null {
  const candidate = normalizeUrlCandidate(raw);
  if (!candidate) return null;

  try {
    const parsed = new URL(candidate.normalized);
    if (!parsed.host) return null;

    const auth = parsed.username
      ? `${parsed.username}${parsed.password ? `:${parsed.password}` : ""}@`
      : "";
    const origin = `${parsed.protocol}//${auth}${parsed.host}`;
    const afterOrigin = candidate.normalized.slice(origin.length);

    // Extract raw query string directly to avoid URLSearchParams mangling bad %XX
    const hashIdx = afterOrigin.indexOf("#");
    const beforeHash = hashIdx >= 0 ? afterOrigin.slice(0, hashIdx) : afterOrigin;
    const rawHash = hashIdx >= 0 ? afterOrigin.slice(hashIdx) : "";
    const queryIdx = beforeHash.indexOf("?");
    const rawPath = queryIdx >= 0 ? beforeHash.slice(0, queryIdx) : beforeHash;
    const rawQuery = queryIdx >= 0 ? beforeHash.slice(queryIdx + 1) : "";

    const pathDecoded = safeDecodePercent(rawPath, false).text;
    const hashDecoded = safeDecodePercent(rawHash, false).text;

    const params: ParsedQueryParam[] = [];
    if (rawQuery.length > 0) {
      for (const segment of rawQuery.split("&")) {
        if (segment === "") continue;
        const eqIdx = segment.indexOf("=");
        const rawKey = eqIdx >= 0 ? segment.slice(0, eqIdx) : segment;
        const rawValue = eqIdx >= 0 ? segment.slice(eqIdx + 1) : "";
        const decKey = safeDecodePercent(rawKey, true);
        const decVal = safeDecodePercent(rawValue, true);
        params.push({
          key: decKey.text,
          value: decVal.text,
          rawKey,
          rawValue,
          hasBadEncoding: decKey.hasBadEncoding || decVal.hasBadEncoding,
        });
      }
    }

    return {
      origin,
      path: pathDecoded,
      hash: hashDecoded,
      hadScheme: candidate.hadScheme,
      params,
    };
  } catch {
    return null;
  }
}

export function isParsableUrl(raw: string): boolean {
  return parseUrlSafe(raw) !== null;
}

/**
 * Detects whether a parameter value is a URL directly, or becomes a URL
 * after decoding 1–2 extra percent-encoding layers (e.g. double-encoded returnurl).
 */
export function detectNestedUrl(
  value: string
): { decodedUrl: string; extraEncodeLayers: number } | null {
  const trimmed = value.trim();
  if (!trimmed) return null;

  if (isParsableUrl(trimmed)) {
    return { decodedUrl: trimmed, extraEncodeLayers: 0 };
  }

  let cur = trimmed;
  for (let layer = 1; layer <= 2; layer++) {
    if (!cur.includes("%")) break;
    const next = safeDecodePercent(cur, false).text.trim();
    if (next === cur) break;
    if (isParsableUrl(next)) {
      return { decodedUrl: next, extraEncodeLayers: layer };
    }
    cur = next;
  }
  return null;
}

export function encodeWithLayers(value: string, layers: number): string {
  let out = value;
  for (let i = 0; i < layers; i++) {
    out = encodeURIComponent(out);
  }
  return out;
}

/**
 * Returns a human-readable decoded representation of a valid URL for display
 * in Advanced Mode, keeping invalid/control `%XX` sequences visible.
 */
export function safeDecodeUrlForDisplay(raw: string): string {
  if (!parseUrlSafe(raw)) return raw;
  return safeDecodePercent(raw, false).text;
}

/**
 * Encodes non-ASCII characters (e.g. Chinese) in a valid URL typed in Advanced
 * Mode without touching URL delimiters or existing `%XX` sequences.
 */
export function safeEncodeUrlFromDisplay(raw: string): string {
  if (!parseUrlSafe(raw)) return raw;
  return raw.replace(/[^\x00-\x7F]+/g, (segment) => encodeURIComponent(segment));
}
