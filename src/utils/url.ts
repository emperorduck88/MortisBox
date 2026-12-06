const COMMON_WEB_TLDS = new Set([
  "com", "cn", "net", "org", "edu", "gov", "io", "co", "ai", "dev", "app", "me", "tv", "gg",
  "xyz", "top", "vip", "info", "biz", "site", "online", "tech", "store", "cloud", "pro", "club",
  "icu", "fun", "live", "wiki", "blog", "news", "shop", "link", "im", "to", "uk", "jp", "kr",
  "de", "fr", "ca", "au", "hk", "tw", "sg", "eu", "us", "ly", "be", "gl", "so", "fm", "la",
  "cc", "ac", "asia", "mobi", "name", "tel", "page", "win", "wang", "xin", "ren", "red", "pub",
  "ltd", "group", "team", "zone", "world", "space", "life", "today", "plus", "show", "video",
  "music", "game", "games", "chat", "social", "design", "studio", "digital", "media", "network",
  "systems", "solutions", "center", "company", "services", "support", "academy", "software",
  "tools", "run", "codes", "wtf", "moe", "in", "ru", "it", "nl", "se", "ch", "es", "br", "pl",
  "cz", "id", "vn", "th", "my", "ph", "nz", "mx", "tr", "ua", "il", "za", "at", "dk", "no",
  "fi", "ie", "pt", "gr", "hu", "ro", "sk", "bg", "hr", "si", "ee", "lv", "lt", "is", "lu",
  "mt", "cy",
]);

const DISALLOWED_FILE_EXTS = new Set([
  "md", "txt", "js", "ts", "py", "go", "rb", "ps1", "bat", "cmd", "exe", "dll", "png", "jpg",
  "jpeg", "gif", "webp", "svg", "mp3", "mp4", "wav", "m4a", "pdf", "doc", "docx", "xls", "xlsx",
  "ppt", "pptx", "zip", "rar", "7z", "tar", "gz", "json", "yaml", "yml", "toml", "xml", "html",
  "htm", "css", "scss", "vue", "jsx", "tsx", "java", "kt", "swift", "cpp", "hpp", "cs", "php",
  "sql", "db", "log", "ini", "cfg", "conf", "env", "lock", "map", "bak", "tmp", "iso", "dmg",
  "pkg", "msi", "apk",
]);

function isUrlBodyChar(ch: string): boolean {
  const code = ch.charCodeAt(0);
  if (code < 0x21 || code > 0x7e) return false;
  return !`"'<>\`{}|\\^`.includes(ch);
}

function isAsciiAlnum(ch: string): boolean {
  const c = ch.charCodeAt(0);
  return (c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122);
}

function trimTrailingUrlPunct(raw: string): string {
  let s = raw;
  while (s.length > 0) {
    const last = s[s.length - 1];
    let strip = false;
    if (`.,;:!?'">`.includes(last)) {
      strip = true;
    } else if (last === ")") {
      const opens = (s.match(/\(/g) || []).length;
      const closes = (s.match(/\)/g) || []).length;
      strip = opens < closes;
    } else if (last === "]") {
      const opens = (s.match(/\[/g) || []).length;
      const closes = (s.match(/\]/g) || []).length;
      strip = opens < closes;
    }
    if (strip) {
      s = s.slice(0, -1);
    } else {
      break;
    }
  }
  return s;
}

function splitAuthorityAndRest(s: string): [string, string] {
  const idx = s.search(/[/?#]/);
  return idx === -1 ? [s, ""] : [s.slice(0, idx), s.slice(idx)];
}

function splitHostAndPort(authority: string): [string, number | null] | null {
  if (!authority) return null;
  const colonIdx = authority.lastIndexOf(":");
  if (colonIdx !== -1) {
    const host = authority.slice(0, colonIdx);
    const portStr = authority.slice(colonIdx + 1);
    if (!host || !/^\d+$/.test(portStr)) return null;
    const port = Number(portStr);
    if (!Number.isInteger(port) || port < 1 || port > 65535) return null;
    return [host, port];
  }
  return [authority, null];
}

function isValidIpv4(host: string): boolean {
  const parts = host.split(".");
  if (parts.length !== 4) return false;
  return parts.every((p) => {
    if (!/^\d{1,3}$/.test(p)) return false;
    const n = Number(p);
    return n >= 0 && n <= 255;
  });
}

function isValidDomainLabels(host: string): boolean {
  if (host.length > 253 || !host.includes(".")) return false;
  for (const label of host.split(".")) {
    if (!label || label.length > 63) return false;
    if (label.startsWith("-") || label.endsWith("-")) return false;
    if (!/^[a-zA-Z0-9-]+$/.test(label)) return false;
  }
  return true;
}

function isValidExplicitHost(host: string): boolean {
  if (host.toLowerCase() === "localhost") return true;
  if (isValidIpv4(host)) return true;
  if (!isValidDomainLabels(host)) return false;
  const tld = host.slice(host.lastIndexOf(".") + 1);
  return tld.length >= 2 && tld.length <= 24 && /^[a-zA-Z]+$/.test(tld);
}

function normalizeBareCandidate(candidate: string): string | null {
  if (candidate.includes("@")) return null;
  const [authority, rest] = splitAuthorityAndRest(candidate);
  const parsed = splitHostAndPort(authority);
  if (!parsed) return null;
  const [host, port] = parsed;

  if (host.toLowerCase() === "localhost") {
    return port !== null ? `http://${candidate}` : null;
  }
  if (isValidIpv4(host)) {
    return port !== null ? `http://${candidate}` : null;
  }
  if (!isValidDomainLabels(host)) return null;

  const tldLower = host.slice(host.lastIndexOf(".") + 1).toLowerCase();
  if (tldLower.length < 2 || tldLower.length > 24 || !/^[a-z]+$/.test(tldLower)) {
    return null;
  }

  const hostLower = host.toLowerCase();
  const labelCount = hostLower.split(".").length;
  const isWww = hostLower.startsWith("www.") && labelCount >= 3;
  const isKnownTld = COMMON_WEB_TLDS.has(tldLower);
  const isPathDevTld = (tldLower === "rs" || tldLower === "sh") && rest.startsWith("/");

  if (isWww && !DISALLOWED_FILE_EXTS.has(tldLower)) {
    return `https://${candidate}`;
  }
  if (isKnownTld || isPathDevTld) {
    return `https://${candidate}`;
  }
  return null;
}

/**
 * Mirrors backend `extract_first_url`: extracts the first HTTP(S) URL or bare web domain
 * contained anywhere in `text`, normalizing bare domains to `https://` (or `http://` for localhost/IPv4:port).
 */
export function extractFirstUrl(text: string): string | null {
  if (!text) return null;
  const len = text.length;
  let i = 0;

  while (i < len) {
    const ch = text[i];
    const prev = i > 0 ? text[i - 1] : null;
    const slice = text.slice(i);

    let schemeLen = 0;
    if (/^https:\/\//i.test(slice)) {
      schemeLen = 8;
    } else if (/^http:\/\//i.test(slice)) {
      schemeLen = 7;
    }

    if (schemeLen > 0) {
      const validLeft = prev === null || !(isAsciiAlnum(prev) || prev === "_" || prev === "-");
      if (validLeft) {
        let end = i + schemeLen;
        while (end < len && isUrlBodyChar(text[end])) {
          end++;
        }
        const raw = trimTrailingUrlPunct(text.slice(i, end));
        if (raw.length > schemeLen) {
          const afterScheme = raw.slice(schemeLen);
          const [authority] = splitAuthorityAndRest(afterScheme);
          const atIdx = authority.lastIndexOf("@");
          const hostPort = atIdx === -1 ? authority : authority.slice(atIdx + 1);
          const parsed = splitHostAndPort(hostPort);
          if (parsed && isValidExplicitHost(parsed[0])) {
            return `${raw.slice(0, schemeLen).toLowerCase()}${afterScheme}`;
          }
        }
      }
    }

    if (isAsciiAlnum(ch)) {
      const validLeft =
        prev === null || !(isAsciiAlnum(prev) || `_-./\\:@`.includes(prev));
      if (validLeft) {
        let end = i;
        while (end < len && isUrlBodyChar(text[end])) {
          end++;
        }
        const raw = trimTrailingUrlPunct(text.slice(i, end));
        if (raw.includes(".") || raw.includes(":")) {
          const normalized = normalizeBareCandidate(raw);
          if (normalized) return normalized;
        }
        i = Math.max(end, i + 1);
        continue;
      }
    }

    i++;
  }

  return null;
}
