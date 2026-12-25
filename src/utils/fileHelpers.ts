export const IMAGE_FILE_EXTS = new Set([
  "png",
  "jpg",
  "jpeg",
  "webp",
  "gif",
  "bmp",
]);

export const EXEC_FILE_EXTS = new Set([
  "exe",
  "msi",
  "bat",
  "cmd",
  "ps1",
  "vbs",
  "vbe",
  "js",
  "jse",
  "wsf",
  "wsh",
  "scr",
  "com",
  "pif",
  "reg",
  "hta",
  "lnk",
  "app",
  "command",
  "sh",
]);

export const NOTE_FILE_CONFIRM_BYTES = 100 * 1024 * 1024;

export function splitFilePaths(contentText: string): string[] {
  return contentText
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
}

export function getFileName(filePath: string): string {
  const cleaned = filePath.replace(/[\\/]+$/, "");
  const idx = Math.max(cleaned.lastIndexOf("\\"), cleaned.lastIndexOf("/"));
  return idx >= 0 ? cleaned.slice(idx + 1) : cleaned;
}

export function getParentDir(filePath: string): string {
  const cleaned = filePath.replace(/[\\/]+$/, "");
  const idx = Math.max(cleaned.lastIndexOf("\\"), cleaned.lastIndexOf("/"));
  if (idx <= 0) return cleaned;
  return cleaned.slice(0, idx);
}

export function getFileExt(filePath: string): string {
  const name = getFileName(filePath);
  const dot = name.lastIndexOf(".");
  if (dot <= 0 || dot === name.length - 1) return "";
  return name.slice(dot + 1).toLowerCase();
}

export function isImageFilePath(filePath: string): boolean {
  return IMAGE_FILE_EXTS.has(getFileExt(filePath));
}

export function isExecutableFilePath(filePath: string): boolean {
  return EXEC_FILE_EXTS.has(getFileExt(filePath));
}

export function toAbsMediaPath(filePath: string): string {
  return `abs:${filePath.replace(/\\/g, "/")}`;
}
