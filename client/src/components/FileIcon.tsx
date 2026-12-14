import type { ReactNode } from "react";
import type { FsEntry } from "../lib/api";
import { classifyFileIcon, type FileIconKind } from "../lib/file_picker_utils";

const KIND_COLOR: Record<FileIconKind, string> = {
  folder: "#f59e0b",
  link: "#0ea5e9",
  image: "#10b981",
  video: "#8b5cf6",
  audio: "#ec4899",
  pdf: "#ef4444",
  word: "#3b82f6",
  excel: "#16a34a",
  ppt: "#f97316",
  archive: "#d97706",
  code: "#06b6d4",
  config: "#6366f1",
  text: "#64748b",
  executable: "#14b8a6",
  android: "#22c55e",
  font: "#f43f5e",
  database: "#7c3aed",
  other: "var(--text-2)",
};

function docFrame(accent: ReactNode) {
  return (
    <>
      <path d="M6.5 3.5h7l4 4v13a1.5 1.5 0 0 1-1.5 1.5h-9.5A1.5 1.5 0 0 1 5 20.5v-15.5A1.5 1.5 0 0 1 6.5 3.5z" />
      <path d="M13.5 3.5v4h4" />
      {accent}
    </>
  );
}

function renderKindBody(kind: FileIconKind): ReactNode {
  switch (kind) {
    case "folder":
      return (
        <path
          d="M3.5 6.5A1.8 1.8 0 0 1 5.3 4.7h4.1l1.8 2h7.5a1.8 1.8 0 0 1 1.8 1.8v9a1.8 1.8 0 0 1-1.8 1.8H5.3a1.8 1.8 0 0 1-1.8-1.8z"
          fill="currentColor"
          fillOpacity={0.14}
        />
      );
    case "link":
      return docFrame(<path d="M9.5 15.5l5-5M11.5 10.5h3v3" />);
    case "image":
      return (
        <>
          <rect x="3.5" y="4.5" width="17" height="15" rx="2" />
          <circle cx="8.8" cy="9.2" r="1.4" />
          <path d="M4.5 17l4.8-4.8 3.2 3.2 2.5-2.5 4.5 4.1" />
        </>
      );
    case "video":
      return (
        <>
          <rect x="3.5" y="5" width="17" height="14" rx="2.2" />
          <polygon points="10 9.2 15.5 12 10 14.8" fill="currentColor" stroke="none" />
        </>
      );
    case "audio":
      return (
        <>
          <path d="M9 17V6.5l9-2V15" />
          <circle cx="7" cy="17.5" r="2.2" />
          <circle cx="16" cy="15.5" r="2.2" />
        </>
      );
    case "pdf":
      return docFrame(
        <>
          <path d="M8.5 13h7" strokeWidth={2.2} />
          <path d="M8.5 16.5h4.5" strokeWidth={2.2} />
        </>,
      );
    case "word":
      return docFrame(<path d="M8.5 12h7M8.5 15.2h7M8.5 18.2h4.5" />);
    case "excel":
      return (
        <>
          <rect x="4" y="4.5" width="16" height="15" rx="2" />
          <path d="M4 9.5h16M4 14.5h16M10 9.5v10" />
        </>
      );
    case "ppt":
      return (
        <>
          <rect x="3.5" y="4.5" width="17" height="12" rx="2" />
          <path d="M12 16.5v3.5M8.5 20h7M8 12.5l2.5-3 2.5 2 3-3.5" />
        </>
      );
    case "archive":
      return (
        <>
          <rect x="4.5" y="4" width="15" height="16" rx="2" />
          <path d="M12 4v10M10 6.5h2M12 9h2M10 11.5h2M9.8 14.5h4.4v2.8a1.2 1.2 0 0 1-1.2 1.2h-2a1.2 1.2 0 0 1-1.2-1.2z" />
        </>
      );
    case "code":
      return (
        <>
          <path d="M8.5 8l-4 4 4 4M15.5 8l4 4-4 4M13.5 6.5l-3 11" />
        </>
      );
    case "config":
      return (
        <>
          <path d="M8.5 5.5c-1.5 0-2 .8-2 2v2.7c0 1-.6 1.6-1.5 1.8.9.2 1.5.8 1.5 1.8v2.7c0 1.2.5 2 2 2" />
          <path d="M15.5 5.5c1.5 0 2 .8 2 2v2.7c0 1 .6 1.6 1.5 1.8-.9.2-1.5.8-1.5 1.8v2.7c0 1.2-.5 2-2 2" />
        </>
      );
    case "text":
      return docFrame(<path d="M8.5 12h7M8.5 15.5h5" />);
    case "executable":
      return (
        <>
          <rect x="3.5" y="4.5" width="17" height="15" rx="2.2" />
          <path d="M7.5 9.5l3 2.5-3 2.5M12.5 14.5h4" />
        </>
      );
    case "android":
      return (
        <>
          <path d="M7 11.5a5 5 0 0 1 10 0v6a1.5 1.5 0 0 1-1.5 1.5h-7A1.5 1.5 0 0 1 7 17.5z" />
          <path d="M8.5 7L7 4.5M15.5 7L17 4.5M7 11.5h10" />
          <circle cx="10" cy="9.5" r=".6" fill="currentColor" stroke="none" />
          <circle cx="14" cy="9.5" r=".6" fill="currentColor" stroke="none" />
        </>
      );
    case "font":
      return (
        <>
          <rect x="4" y="4" width="16" height="16" rx="2.2" />
          <path d="M8.5 16.5L12 7.5l3.5 9M9.7 13.8h4.6" />
        </>
      );
    case "database":
      return (
        <>
          <ellipse cx="12" cy="6.5" rx="6.5" ry="2.5" />
          <path d="M5.5 6.5v11c0 1.4 2.9 2.5 6.5 2.5s6.5-1.1 6.5-2.5v-11" />
          <path d="M5.5 12c0 1.4 2.9 2.5 6.5 2.5s6.5-1.1 6.5-2.5" />
        </>
      );
    case "other":
      return docFrame(null);
  }
}

/** Extension-aware file or folder icon for the PC file picker. */
export function FileEntryIcon({
  entry,
  size = 16,
}: {
  entry: Pick<FsEntry, "name" | "kind">;
  size?: number;
}) {
  const kind = classifyFileIcon(entry);
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      style={{ color: KIND_COLOR[kind] }}
    >
      {renderKindBody(kind)}
    </svg>
  );
}
