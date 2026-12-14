import type { FsEntry } from "./api";

export type FileIconKind =
  | "folder"
  | "link"
  | "image"
  | "video"
  | "audio"
  | "pdf"
  | "word"
  | "excel"
  | "ppt"
  | "archive"
  | "code"
  | "config"
  | "text"
  | "executable"
  | "android"
  | "font"
  | "database"
  | "other";

export type FileSortField = "name" | "mtime";
export type FileSortDir = "asc" | "desc";

export interface FileSort {
  field: FileSortField;
  dir: FileSortDir;
}

export const DEFAULT_FILE_SORT: FileSort = { field: "name", dir: "asc" };

const EXT_KIND_GROUPS: ReadonlyArray<readonly [FileIconKind, readonly string[]]> = [
  [
    "image",
    [
      "png",
      "jpg",
      "jpeg",
      "gif",
      "webp",
      "svg",
      "bmp",
      "ico",
      "heic",
      "heif",
      "avif",
      "tif",
      "tiff",
      "psd",
      "raw",
      "cr2",
      "nef",
      "dng",
    ],
  ],
  [
    "video",
    ["mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v", "mpg", "mpeg", "3gp", "rmvb", "vob"],
  ],
  ["audio", ["mp3", "wav", "flac", "aac", "ogg", "m4a", "wma", "opus", "mid", "midi", "ape", "aiff"]],
  ["pdf", ["pdf"]],
  ["word", ["doc", "docx", "odt", "rtf", "pages", "wps"]],
  ["excel", ["xls", "xlsx", "csv", "ods", "numbers", "tsv", "et"]],
  ["ppt", ["ppt", "pptx", "odp", "key", "dps"]],
  ["archive", ["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "cab", "dmg", "pkg"]],
  [
    "code",
    [
      "js",
      "jsx",
      "ts",
      "tsx",
      "mjs",
      "cjs",
      "py",
      "rs",
      "go",
      "java",
      "kt",
      "kts",
      "c",
      "h",
      "cpp",
      "hpp",
      "cc",
      "cs",
      "swift",
      "rb",
      "php",
      "html",
      "htm",
      "css",
      "scss",
      "less",
      "vue",
      "svelte",
      "sql",
      "lua",
      "dart",
      "r",
      "scala",
      "zig",
      "pl",
      "groovy",
      "gradle",
    ],
  ],
  ["config", ["json", "jsonc", "yaml", "yml", "toml", "xml", "ini", "cfg", "conf", "env", "properties", "lock"]],
  ["text", ["txt", "md", "markdown", "log", "rst", "tex", "nfo", "srt", "ass", "vtt", "lrc"]],
  ["executable", ["exe", "msi", "bat", "cmd", "ps1", "sh", "bash", "zsh", "app", "appimage", "deb", "rpm", "bin", "dll", "so", "dylib"]],
  ["android", ["apk", "aab", "xapk", "apks"]],
  ["font", ["ttf", "otf", "woff", "woff2", "eot"]],
  ["database", ["db", "sqlite", "sqlite3", "mdb", "accdb", "parquet"]],
];

const EXT_TO_KIND: ReadonlyMap<string, FileIconKind> = (() => {
  const map = new Map<string, FileIconKind>();
  for (const [kind, exts] of EXT_KIND_GROUPS) {
    for (const ext of exts) map.set(ext, kind);
  }
  return map;
})();

const CODE_BASENAMES = new Set(["dockerfile", "makefile", "cmakelists.txt"]);

/** Classify an entry into a display icon category by kind and filename extension. */
export function classifyFileIcon(entry: Pick<FsEntry, "name" | "kind">): FileIconKind {
  if (entry.kind === "dir") return "folder";
  if (entry.kind === "link") return "link";
  const lower = entry.name.toLowerCase();
  if (CODE_BASENAMES.has(lower)) return "code";
  const dot = lower.lastIndexOf(".");
  if (dot <= 0 || dot === lower.length - 1) return "other";
  const ext = lower.slice(dot + 1);
  return EXT_TO_KIND.get(ext) ?? "other";
}

function pad2(n: number): string {
  return n < 10 ? `0${n}` : `${n}`;
}

/** Format a millisecond timestamp in local time as `YYYY-MM-DD HH:mm:ss`. */
export function formatMtime(ms?: number | null): string {
  if (!ms || ms <= 0) return "—";
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return "—";
  return (
    `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ` +
    `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`
  );
}

/** Compute the next sort state when clicking a sort field header. */
export function nextFileSort(current: FileSort, field: FileSortField): FileSort {
  if (current.field === field) {
    return { field, dir: current.dir === "asc" ? "desc" : "asc" };
  }
  return { field, dir: field === "mtime" ? "desc" : "asc" };
}

function compareNamesAsc(a: string, b: string): number {
  const nat = a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" });
  if (nat !== 0) return nat;
  return a < b ? -1 : a > b ? 1 : 0;
}

/** Return a new sorted list of entries, always keeping directories before files/links. */
export function sortFsEntries(entries: readonly FsEntry[], sort: FileSort): FsEntry[] {
  const factor = sort.dir === "asc" ? 1 : -1;
  return [...entries].sort((a, b) => {
    const aDir = a.kind === "dir";
    const bDir = b.kind === "dir";
    if (aDir !== bDir) return aDir ? -1 : 1;
    if (sort.field === "mtime") {
      const am = a.mtime && a.mtime > 0 ? a.mtime : 0;
      const bm = b.mtime && b.mtime > 0 ? b.mtime : 0;
      if (am !== bm) return (am < bm ? -1 : 1) * factor;
      return compareNamesAsc(a.name, b.name);
    }
    return compareNamesAsc(a.name, b.name) * factor;
  });
}
