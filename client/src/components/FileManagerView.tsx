import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type DragEvent as ReactDragEvent,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { closeTab } from "../lib/actions";
import {
  api,
  type FileRateLimit,
  type FsConflict,
  type FsEntry,
  type FsRoot,
} from "../lib/api";
import { joinFsPath, type FileManagerController } from "../lib/file_manager";
import {
  formatMtime,
  sortFsEntries,
  type FileSort,
  type FileSortField,
} from "../lib/file_picker_utils";
import type { FileSession } from "../lib/files_session";
import { t, useT } from "../lib/i18n";
import { formatBytes, formatSpeed, problemText } from "../lib/messages";
import { useSession, useSessionTitle } from "../lib/store";
import { FileEntryIcon } from "./FileIcon";
import {
  IconArrowLeft,
  IconArrowUp,
  IconChevron,
  IconClose,
  IconDownload,
  IconFolder,
  IconFolderPlus,
  IconHardDrive,
  IconHome,
  IconPencil,
  IconRefresh,
  IconSearch,
  IconTrash,
  IconUpload,
  IconWarn,
} from "./Icons";

type Side = "local" | "remote";

type PromptState =
  | null
  | { kind: "mkdir"; side: Side; value: string }
  | { kind: "rename"; side: Side; path: string; value: string }
  | { kind: "delete"; side: Side; paths: string[] };

type ContextMenuState = {
  side: Side;
  x: number;
  y: number;
  entry: FsEntry | null;
};

const RATE_OPTIONS: FileRateLimit[] = ["auto", "2m", "5m", "10m", "unlimited"];
const CONFLICT_OPTIONS: FsConflict[] = ["rename", "overwrite", "skip"];

function splitBreadcrumbs(path: string): { label: string; full: string }[] {
  if (!path) return [];
  if (/^[A-Za-z]:\\/.test(path)) {
    const drive = path.slice(0, 3);
    const rest = path.slice(3).split(/\\+/).filter(Boolean);
    const out = [{ label: drive.slice(0, 2), full: drive }];
    let cur = drive;
    for (const seg of rest) {
      cur = cur.endsWith("\\") ? `${cur}${seg}` : `${cur}\\${seg}`;
      out.push({ label: seg, full: cur });
    }
    return out;
  }
  const rest = path.split("/").filter(Boolean);
  const out = [{ label: "/", full: "/" }];
  let cur = "";
  for (const seg of rest) {
    cur = `${cur}/${seg}`;
    out.push({ label: seg, full: cur });
  }
  return out;
}

function formatEta(done: number, total: number, speedBps: number): string {
  if (speedBps <= 0 || total <= done) return "";
  const secs = Math.ceil((total - done) / speedBps);
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  const rem = secs % 60;
  return mins < 60 ? `${mins}m ${rem}s` : `${Math.floor(mins / 60)}h ${mins % 60}m`;
}

function rootLabel(r: FsRoot): string {
  switch (r.kind) {
    case "desktop":
      return t("files.root.desktop");
    case "downloads":
      return t("files.root.downloads");
    case "documents":
      return t("files.root.documents");
    case "home":
      return t("files.root.home");
    default:
      return r.name;
  }
}

export function FileManagerTab({ s }: { s: FileSession }) {
  useT();
  useSession(s);
  const title = useSessionTitle(s);
  const [pairing, setPairing] = useState("");
  const needsPairing =
    s.state === "closed" &&
    (s.closedReason?.kind === "pairingRequired" ||
      s.closedReason?.kind === "pairingFailed" ||
      s.closedReason?.kind === "pairingUnavailable" ||
      s.closedReason?.kind === "hostKeyChanged");

  return (
    <div className="fm-tab">
      <FileManagerView fm={s.fm} hostTitle={title} />
      {s.state !== "live" && (
        <div className="stage-overlay">
          {s.state === "closed" ? (
            <div className="overlay-card">
              <IconWarn size={28} />
              <div className="overlay-title">{s.retries > 0 ? t("session.reconnectFailed") : t("session.lost")}</div>
              <div className="muted">{s.closedReason ? problemText(s.closedReason) : t("session.ended")}</div>
              {needsPairing && (
                <input
                  className="pairing-input"
                  value={pairing}
                  inputMode="numeric"
                  autoComplete="off"
                  placeholder="000 000"
                  aria-label={t("connect.pairing")}
                  autoFocus
                  onChange={(e) => setPairing(e.target.value.replace(/\D/g, "").slice(0, 6))}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && pairing.length === 6) s.pairWith(pairing);
                  }}
                />
              )}
              <div className="overlay-actions">
                {needsPairing ? (
                  <button className="primary-btn small" disabled={pairing.length !== 6} onClick={() => s.pairWith(pairing)}>
                    <IconRefresh size={16} />
                    {t("session.pairAndReconnect")}
                  </button>
                ) : (
                  <button className="primary-btn small" onClick={() => s.reconnect()}>
                    <IconRefresh size={16} />
                    {t("session.reconnect")}
                  </button>
                )}
                <button className="ghost-btn" onClick={() => closeTab(s.id)}>
                  {t("session.close")}
                </button>
              </div>
            </div>
          ) : s.state === "waiting" ? (
            <div className="overlay-card">
              <span className="spinner large" />
              <div className="overlay-title">{t("session.waiting")}</div>
              <div className="muted small">{t("session.waitingHint")}</div>
              <div className="overlay-actions">
                <button className="ghost-btn" onClick={() => closeTab(s.id)}>
                  {t("session.close")}
                </button>
              </div>
            </div>
          ) : (
            <div className="overlay-card">
              <span className="spinner large" />
              <div className="overlay-title">
                {s.state === "reconnecting" ? t("session.reconnecting") : t("session.connecting")}
              </div>
              {s.closedReason && <div className="muted small">{problemText(s.closedReason)}</div>}
              {s.retries > 0 && <div className="muted small">{t("session.attempt", { n: s.retries })}</div>}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

export function FileManagerView({
  fm,
  hostTitle,
  embedded = false,
  onClose,
}: {
  fm: FileManagerController;
  hostTitle: string;
  embedded?: boolean;
  onClose?: () => void;
}) {
  useT();
  useSyncExternalStore(fm.subscribe, fm.getVersion);

  const [queueOpen, setQueueOpen] = useState(true);
  const [prompt, setPrompt] = useState<PromptState>(null);
  const [opError, setOpError] = useState<string | null>(null);
  const [menu, setMenu] = useState<ContextMenuState | null>(null);
  const [dragTarget, setDragTarget] = useState<Side | null>(null);
  const [nativeOverRemote, setNativeOverRemote] = useState(false);

  const remotePaneRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!opError) return;
    const timer = window.setTimeout(() => setOpError(null), 4000);
    return () => clearTimeout(timer);
  }, [opError]);

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    window.addEventListener("click", close);
    window.addEventListener("blur", close);
    return () => {
      window.removeEventListener("click", close);
      window.removeEventListener("blur", close);
    };
  }, [menu]);

  // 桌面版 Tauri 原生文件拖放：外部系统文件拖到远端面板直接上传
  useEffect(() => {
    if (api.kind !== "desktop") return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    const inRemote = (x: number, y: number) => {
      const el = remotePaneRef.current;
      if (!el) return false;
      const dpr = window.devicePixelRatio || 1;
      const cx = x / dpr;
      const cy = y / dpr;
      const r = el.getBoundingClientRect();
      return cx >= r.left && cx <= r.right && cy >= r.top && cy <= r.bottom;
    };
    void getCurrentWindow()
      .onDragDropEvent((ev) => {
        if (ev.payload.type === "over" || ev.payload.type === "enter") {
          setNativeOverRemote(inRemote(ev.payload.position.x, ev.payload.position.y));
        } else if (ev.payload.type === "leave") {
          setNativeOverRemote(false);
        } else if (ev.payload.type === "drop") {
          setNativeOverRemote(false);
          const { paths, position } = ev.payload;
          if (paths.length === 0 || !inRemote(position.x, position.y)) return;
          void fm.uploadPaths(paths).catch((e) => setOpError(e instanceof Error ? e.message : String(e)));
        }
      })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [fm]);

  const runAction = useCallback(async (fn: () => Promise<unknown>) => {
    try {
      setOpError(null);
      await fn();
    } catch (e) {
      setOpError(e instanceof Error ? e.message : String(e));
    }
  }, []);

  const uploadSelected = useCallback(() => {
    const paths = fm.selectedLocalPaths();
    if (paths.length === 0) return;
    void runAction(() => fm.uploadPaths(paths));
  }, [fm, runAction]);

  const downloadSelected = useCallback(() => {
    const paths = fm.selectedRemotePaths();
    if (paths.length === 0) return;
    void runAction(() => fm.downloadPaths(paths));
  }, [fm, runAction]);

  const openMkdir = (side: Side) => setPrompt({ kind: "mkdir", side, value: "" });

  const openRename = (side: Side) => {
    const path = side === "local" ? fm.selectedLocalPaths()[0] : fm.selectedRemotePaths()[0];
    if (!path) return;
    const name = path.split(/[\\/]/).filter(Boolean).pop() ?? "";
    setPrompt({ kind: "rename", side, path, value: name });
  };

  const openDelete = (side: Side) => {
    const paths = side === "local" ? fm.selectedLocalPaths() : fm.selectedRemotePaths();
    if (paths.length === 0) return;
    setPrompt({ kind: "delete", side, paths });
  };

  const submitPrompt = async () => {
    if (!prompt) return;
    const p = prompt;
    setPrompt(null);
    if (p.kind === "mkdir") {
      const name = p.value.trim();
      if (!name) return;
      await runAction(() => (p.side === "local" ? fm.mkdirLocal(name) : fm.mkdirRemote(name)));
    } else if (p.kind === "rename") {
      const newName = p.value.trim();
      if (!newName) return;
      await runAction(() => (p.side === "local" ? fm.renameLocal(p.path, newName) : fm.renameRemote(p.path, newName)));
    } else if (p.kind === "delete") {
      await runAction(() => (p.side === "local" ? fm.deleteLocal(p.paths) : fm.deleteRemote(p.paths)));
    }
  };

  const query = fm.search.trim().toLowerCase();
  const localFiltered = useMemo(() => {
    const base = query ? fm.localEntries.filter((e) => e.name.toLowerCase().includes(query)) : fm.localEntries;
    return sortFsEntries(base, fm.localSort);
  }, [fm.localEntries, fm.localSort, query]);
  const remoteFiltered = useMemo(() => {
    const base = query ? fm.remoteEntries.filter((e) => e.name.toLowerCase().includes(query)) : fm.remoteEntries;
    return sortFsEntries(base, fm.remoteSort);
  }, [fm.remoteEntries, fm.remoteSort, query]);

  const activeJobs = fm.activeTransferCount;

  return (
    <div className={`fm-view ${embedded ? "embedded" : ""}`}>
      <header className="fm-topbar">
        <div className="fm-title">
          <IconFolder size={17} />
          <span>{t("files.title", { name: hostTitle })}</span>
        </div>
        <div className="fm-top-controls">
          <label className="fm-search">
            <IconSearch size={14} />
            <input
              value={fm.search}
              placeholder={t("files.search")}
              onChange={(e) => fm.setSearch(e.target.value)}
              onKeyDown={(e) => e.key === "Escape" && fm.setSearch("")}
            />
          </label>
          <label className="fm-select-wrap">
            <span className="fm-select-label">{t("files.rateLimit")}</span>
            <select
              className="fm-select"
              value={fm.rateLimit}
              onChange={(e) => void runAction(() => fm.setRateLimit(e.target.value as FileRateLimit))}
            >
              {RATE_OPTIONS.map((r) => (
                <option key={r} value={r}>
                  {t(`files.rate.${r}` as const)}
                </option>
              ))}
            </select>
          </label>
          <label className="fm-select-wrap">
            <span className="fm-select-label">{t("files.conflict")}</span>
            <select
              className="fm-select"
              value={fm.conflict}
              onChange={(e) => fm.setConflict(e.target.value as FsConflict)}
            >
              {CONFLICT_OPTIONS.map((c) => (
                <option key={c} value={c}>
                  {t(`files.conflict.${c}` as const)}
                </option>
              ))}
            </select>
          </label>
          {embedded && onClose && (
            <button className="ghost-btn small" title={t("files.closePanel")} onClick={onClose}>
              <IconClose size={14} />
              <span>{t("session.close")}</span>
            </button>
          )}
        </div>
      </header>

      {opError && (
        <div className="fm-error-banner" role="alert">
          <IconWarn size={15} />
          <span>{opError}</span>
          <button className="icon-btn" onClick={() => setOpError(null)}>
            <IconClose size={12} />
          </button>
        </div>
      )}

      <div className="fm-panes">
        <FilePane
          side="local"
          title={t("files.localPane")}
          roots={fm.localRoots}
          path={fm.localPath}
          parent={fm.localParent}
          entries={localFiltered}
          total={fm.localTotal}
          hasMore={fm.localCursor !== null}
          loading={fm.localLoading}
          loadingMore={fm.localLoadingMore}
          error={fm.localError}
          selected={fm.localSelected}
          sort={fm.localSort}
          canBack={fm.localHistory.length > 0}
          dropActive={dragTarget === "local"}
          dropHint={t("files.dropDownload")}
          transferLabel={t("files.upload")}
          selectionHint={fm.localSelected.size > 0 ? t("files.selectedSend", { n: fm.localSelected.size }) : null}
          onBack={() => void fm.localBack()}
          onUp={() => void fm.localUp()}
          onRefresh={() => void fm.refreshLocal()}
          onNavigate={(p) => void fm.navigateLocal(p)}
          onLoadMore={() => void fm.loadMoreLocal()}
          onSelect={(name, multi) => fm.toggleLocalSelect(name, multi)}
          onSelectAll={() => (fm.localSelected.size === localFiltered.length ? fm.clearLocalSelection() : fm.selectAllLocal())}
          onSort={(field) => fm.toggleLocalSort(field)}
          onTransfer={uploadSelected}
          onMkdir={() => openMkdir("local")}
          onRename={() => openRename("local")}
          onDelete={() => openDelete("local")}
          onContextMenu={(x, y, entry) => {
            if (entry && !fm.localSelected.has(entry.name)) fm.setLocalSelection([entry.name]);
            setMenu({ side: "local", x, y, entry });
          }}
          onDragStartPane={(e) => {
            if (fm.localSelected.size === 0) return;
            e.dataTransfer.setData("application/x-airhand-fm", "local");
            e.dataTransfer.effectAllowed = "copy";
          }}
          onDragOverPane={(e) => {
            if (!e.dataTransfer.types.includes("application/x-airhand-fm")) return;
            e.preventDefault();
            e.dataTransfer.dropEffect = "copy";
            if (dragTarget !== "local") setDragTarget("local");
          }}
          onDragLeavePane={() => setDragTarget((cur) => (cur === "local" ? null : cur))}
          onDropPane={(e) => {
            e.preventDefault();
            setDragTarget(null);
            if (e.dataTransfer.getData("application/x-airhand-fm") === "remote") {
              downloadSelected();
            }
          }}
        />

        <FilePane
          ref={remotePaneRef}
          side="remote"
          title={t("files.remotePane")}
          roots={fm.remoteRoots}
          path={fm.remotePath}
          parent={fm.remoteParent}
          entries={remoteFiltered}
          total={fm.remoteTotal}
          hasMore={fm.remoteCursor !== null}
          loading={fm.remoteLoading}
          loadingMore={fm.remoteLoadingMore}
          error={fm.remoteError}
          selected={fm.remoteSelected}
          sort={fm.remoteSort}
          canBack={fm.remoteHistory.length > 0}
          dropActive={dragTarget === "remote" || nativeOverRemote}
          dropHint={t("files.dropUpload")}
          transferLabel={t("files.download")}
          selectionHint={fm.remoteSelected.size > 0 ? t("files.selectedRecv", { n: fm.remoteSelected.size }) : null}
          onBack={() => void fm.remoteBack()}
          onUp={() => void fm.remoteUp()}
          onRefresh={() => void fm.refreshRemote()}
          onNavigate={(p) => void fm.navigateRemote(p)}
          onLoadMore={() => void fm.loadMoreRemote()}
          onSelect={(name, multi) => fm.toggleRemoteSelect(name, multi)}
          onSelectAll={() =>
            fm.remoteSelected.size === remoteFiltered.length ? fm.clearRemoteSelection() : fm.selectAllRemote()
          }
          onSort={(field) => fm.toggleRemoteSort(field)}
          onTransfer={downloadSelected}
          onMkdir={() => openMkdir("remote")}
          onRename={() => openRename("remote")}
          onDelete={() => openDelete("remote")}
          onContextMenu={(x, y, entry) => {
            if (entry && !fm.remoteSelected.has(entry.name)) fm.setRemoteSelection([entry.name]);
            setMenu({ side: "remote", x, y, entry });
          }}
          onDragStartPane={(e) => {
            if (fm.remoteSelected.size === 0) return;
            e.dataTransfer.setData("application/x-airhand-fm", "remote");
            e.dataTransfer.effectAllowed = "copy";
          }}
          onDragOverPane={(e) => {
            if (!e.dataTransfer.types.includes("application/x-airhand-fm")) return;
            e.preventDefault();
            e.dataTransfer.dropEffect = "copy";
            if (dragTarget !== "remote") setDragTarget("remote");
          }}
          onDragLeavePane={() => setDragTarget((cur) => (cur === "remote" ? null : cur))}
          onDropPane={(e) => {
            e.preventDefault();
            setDragTarget(null);
            if (e.dataTransfer.getData("application/x-airhand-fm") === "local") {
              uploadSelected();
            }
          }}
        />
      </div>

      <section className={`fm-queue ${queueOpen ? "open" : "collapsed"}`}>
        <div className="fm-queue-head" onClick={() => setQueueOpen((v) => !v)}>
          <div className="fm-queue-title">
            <IconChevron size={14} className={`fm-chevron ${queueOpen ? "open" : ""}`} />
            <span>{t("files.queue")}</span>
            {activeJobs > 0 && <span className="fm-queue-badge">{t("files.queueActive", { n: activeJobs })}</span>}
          </div>
          <button
            className="text-btn"
            onClick={(e) => {
              e.stopPropagation();
              fm.clearCompletedJobs();
            }}
          >
            {t("files.queueClear")}
          </button>
        </div>
        {queueOpen && (
          <div className="fm-queue-body">
            {fm.jobs.length === 0 ? (
              <div className="fm-queue-empty">{t("files.queueEmpty")}</div>
            ) : (
              fm.jobs.map((job) => {
                const pct =
                  job.totalBytes > 0
                    ? Math.min(100, Math.round((job.doneBytes * 100) / job.totalBytes))
                    : job.state === "completed"
                      ? 100
                      : 0;
                const eta = job.state === "active" ? formatEta(job.doneBytes, job.totalBytes, job.speedBps) : "";
                return (
                  <div key={job.jobId} className={`fm-job ${job.state}`}>
                    <span className="fm-job-dir">
                      {job.direction === "send" ? <IconUpload size={14} /> : <IconDownload size={14} />}
                    </span>
                    <div className="fm-job-main">
                      <div className="fm-job-top">
                        <span className="fm-job-name" title={job.destDir}>
                          {job.fileName || job.destDir}
                        </span>
                        <span className="fm-job-meta">
                          {job.totalFiles > 0 && `${job.doneFiles}/${job.totalFiles} · `}
                          {formatBytes(job.doneBytes)} / {formatBytes(job.totalBytes)}
                          {job.state === "active" && job.speedBps > 0 && ` · ${formatSpeed(job.speedBps)}`}
                          {eta && ` · ${eta}`}
                          {` · ${t(`files.state.${job.state}` as const)}`}
                        </span>
                      </div>
                      <div className="fm-progress-track">
                        <div className={`fm-progress-fill ${job.state}`} style={{ width: `${pct}%` }} />
                      </div>
                    </div>
                    {job.state === "active" && (
                      <button className="ghost-btn small" onClick={() => void fm.cancelJob(job.jobId)}>
                        {t("files.cancel")}
                      </button>
                    )}
                  </div>
                );
              })
            )}
          </div>
        )}
      </section>

      {menu && (
        <div
          className="fm-ctx-menu"
          style={{ left: Math.min(menu.x, window.innerWidth - 180), top: Math.min(menu.y, window.innerHeight - 200) }}
          onClick={(e) => e.stopPropagation()}
        >
          {(menu.side === "local" ? fm.localSelected.size : fm.remoteSelected.size) > 0 && (
            <button
              className="dd-item"
              onClick={() => {
                setMenu(null);
                if (menu.side === "local") uploadSelected();
                else downloadSelected();
              }}
            >
              {menu.side === "local" ? <IconUpload size={14} /> : <IconDownload size={14} />}
              <span>{menu.side === "local" ? t("files.upload") : t("files.download")}</span>
            </button>
          )}
          <button
            className="dd-item"
            onClick={() => {
              setMenu(null);
              openMkdir(menu.side);
            }}
          >
            <IconFolderPlus size={14} />
            <span>{t("files.mkdir")}</span>
          </button>
          {(menu.side === "local" ? fm.localSelected.size : fm.remoteSelected.size) === 1 && (
            <button
              className="dd-item"
              onClick={() => {
                setMenu(null);
                openRename(menu.side);
              }}
            >
              <IconPencil size={14} />
              <span>{t("files.rename")}</span>
            </button>
          )}
          {(menu.side === "local" ? fm.localSelected.size : fm.remoteSelected.size) > 0 && (
            <button
              className="dd-item danger"
              onClick={() => {
                setMenu(null);
                openDelete(menu.side);
              }}
            >
              <IconTrash size={14} />
              <span>{t("files.delete")}</span>
            </button>
          )}
        </div>
      )}

      {prompt && (
        <div className="fm-modal-backdrop" onClick={() => setPrompt(null)}>
          <div className="fm-modal" onClick={(e) => e.stopPropagation()}>
            <h3 className="fm-modal-title">
              {prompt.kind === "mkdir"
                ? t("files.prompt.mkdirTitle")
                : prompt.kind === "rename"
                  ? t("files.prompt.renameTitle")
                  : t("files.prompt.deleteTitle")}
            </h3>
            {prompt.kind === "delete" ? (
              <p className="fm-modal-body">{t("files.prompt.deleteBody", { n: prompt.paths.length })}</p>
            ) : (
              <input
                className="fm-modal-input"
                autoFocus
                value={prompt.value}
                placeholder={
                  prompt.kind === "mkdir" ? t("files.prompt.mkdirPlaceholder") : t("files.prompt.renamePlaceholder")
                }
                onChange={(e) => setPrompt({ ...prompt, value: e.target.value })}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void submitPrompt();
                  else if (e.key === "Escape") setPrompt(null);
                }}
              />
            )}
            <div className="fm-modal-actions">
              <button className="ghost-btn" onClick={() => setPrompt(null)}>
                {t("files.prompt.cancel")}
              </button>
              <button
                className={prompt.kind === "delete" ? "danger-btn" : "primary-btn"}
                onClick={() => void submitPrompt()}
              >
                {prompt.kind === "delete" ? t("files.prompt.deleteOk") : t("files.prompt.ok")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

interface FilePaneProps {
  ref?: React.Ref<HTMLDivElement>;
  side: Side;
  title: string;
  roots: FsRoot[];
  path: string;
  parent: string | null;
  entries: FsEntry[];
  total: number;
  hasMore: boolean;
  loading: boolean;
  loadingMore: boolean;
  error: string | null;
  selected: Set<string>;
  sort: FileSort;
  canBack: boolean;
  dropActive: boolean;
  dropHint: string;
  transferLabel: string;
  selectionHint: string | null;
  onBack: () => void;
  onUp: () => void;
  onRefresh: () => void;
  onNavigate: (path: string) => void;
  onLoadMore: () => void;
  onSelect: (name: string, multi: boolean) => void;
  onSelectAll: () => void;
  onSort: (field: FileSortField) => void;
  onTransfer: () => void;
  onMkdir: () => void;
  onRename: () => void;
  onDelete: () => void;
  onContextMenu: (x: number, y: number, entry: FsEntry | null) => void;
  onDragStartPane: (e: ReactDragEvent<HTMLDivElement>) => void;
  onDragOverPane: (e: ReactDragEvent<HTMLDivElement>) => void;
  onDragLeavePane: (e: ReactDragEvent<HTMLDivElement>) => void;
  onDropPane: (e: ReactDragEvent<HTMLDivElement>) => void;
}

function FilePane({
  ref,
  side,
  title,
  roots,
  path,
  parent,
  entries,
  total,
  hasMore,
  loading,
  loadingMore,
  error,
  selected,
  sort,
  canBack,
  dropActive,
  dropHint,
  transferLabel,
  selectionHint,
  onBack,
  onUp,
  onRefresh,
  onNavigate,
  onLoadMore,
  onSelect,
  onSelectAll,
  onSort,
  onTransfer,
  onMkdir,
  onRename,
  onDelete,
  onContextMenu,
  onDragStartPane,
  onDragOverPane,
  onDragLeavePane,
  onDropPane,
}: FilePaneProps) {
  const t = useT();
  const [editingPath, setEditingPath] = useState(false);
  const [pathDraft, setPathDraft] = useState(path);
  const crumbs = useMemo(() => splitBreadcrumbs(path), [path]);

  useEffect(() => {
    setPathDraft(path);
    setEditingPath(false);
  }, [path]);

  const handleScroll = (e: React.UIEvent<HTMLDivElement>) => {
    if (!hasMore || loading || loadingMore) return;
    const el = e.currentTarget;
    if (el.scrollTop + el.clientHeight >= el.scrollHeight * 0.8) {
      onLoadMore();
    }
  };

  const allChecked = entries.length > 0 && entries.every((e) => selected.has(e.name));

  return (
    <div
      ref={ref}
      className={`fm-pane ${side} ${dropActive ? "drop-active" : ""}`}
      onDragOver={onDragOverPane}
      onDragLeave={onDragLeavePane}
      onDrop={onDropPane}
    >
      <div className="fm-pane-head">
        <div className="fm-pane-title">
          <span>{title}</span>
          {selectionHint ? (
            <span className="fm-sel-hint">{selectionHint}</span>
          ) : (
            <span className="fm-count-hint">{t("files.itemsCount", { n: total })}</span>
          )}
        </div>
        <div className="fm-pane-actions">
          <button className="primary-btn small" disabled={selected.size === 0 || !path} onClick={onTransfer}>
            {side === "local" ? <IconUpload size={13} /> : <IconDownload size={13} />}
            <span>{transferLabel}</span>
          </button>
          <button className="icon-btn" title={t("files.mkdir")} disabled={!path} onClick={onMkdir}>
            <IconFolderPlus size={15} />
          </button>
          <button className="icon-btn" title={t("files.rename")} disabled={selected.size !== 1} onClick={onRename}>
            <span className="fm-txt-icon">Aa</span>
          </button>
          <button className="icon-btn" title={t("files.delete")} disabled={selected.size === 0} onClick={onDelete}>
            <IconTrash size={14} />
          </button>
        </div>
      </div>

      <div className="fm-nav">
        <button className="icon-btn" title={t("files.back")} disabled={!canBack} onClick={onBack}>
          <IconArrowLeft size={14} />
        </button>
        <button className="icon-btn" title={t("files.up")} disabled={!parent} onClick={onUp}>
          <IconArrowUp size={14} />
        </button>
        <button className="icon-btn" title={t("files.refresh")} onClick={onRefresh}>
          <IconRefresh size={14} />
        </button>
        {editingPath ? (
          <input
            className="fm-path-input"
            autoFocus
            value={pathDraft}
            onChange={(e) => setPathDraft(e.target.value)}
            onBlur={() => setEditingPath(false)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                setEditingPath(false);
                if (pathDraft.trim()) onNavigate(pathDraft.trim());
              } else if (e.key === "Escape") {
                setPathDraft(path);
                setEditingPath(false);
              }
            }}
          />
        ) : (
          <div className="fm-breadcrumbs" onClick={() => setEditingPath(true)}>
            {crumbs.map((c, idx) => (
              <span key={c.full} className="fm-crumb-wrap">
                {idx > 0 && <span className="fm-crumb-sep">/</span>}
                <button
                  className="fm-crumb"
                  onClick={(e) => {
                    e.stopPropagation();
                    onNavigate(c.full);
                  }}
                >
                  {c.label}
                </button>
              </span>
            ))}
          </div>
        )}
      </div>

      <div className="fm-pane-body">
        <aside className="fm-roots">
          {roots.map((r) => {
            const active = path.toLowerCase() === r.path.toLowerCase();
            return (
              <button
                key={r.id}
                className={`fm-root-item ${active ? "active" : ""}`}
                title={
                  r.freeBytes != null && r.totalBytes != null
                    ? `${r.path} (${formatBytes(r.freeBytes)} / ${formatBytes(r.totalBytes)})`
                    : r.path
                }
                onClick={() => onNavigate(r.path)}
              >
                {r.kind === "drive" || r.kind === "volume" ? (
                  <IconHardDrive size={14} />
                ) : r.kind === "home" ? (
                  <IconHome size={14} />
                ) : (
                  <IconFolder size={14} />
                )}
                <span className="fm-root-name">{rootLabel(r)}</span>
              </button>
            );
          })}
        </aside>

        <div
          className="fm-table-wrap"
          onScroll={handleScroll}
          onContextMenu={(e: ReactMouseEvent<HTMLDivElement>) => {
            if (e.target === e.currentTarget) {
              e.preventDefault();
              onContextMenu(e.clientX, e.clientY, null);
            }
          }}
        >
          {error ? (
            <div className="fm-empty error">{error}</div>
          ) : loading && entries.length === 0 ? (
            <div className="fm-empty">{t("files.loading")}</div>
          ) : entries.length === 0 ? (
            <div className="fm-empty">{t("files.emptyDir")}</div>
          ) : (
            <table className="fm-table">
              <thead>
                <tr>
                  <th className="fm-col-chk">
                    <input type="checkbox" checked={allChecked} onChange={onSelectAll} />
                  </th>
                  <th aria-sort={sort.field === "name" ? (sort.dir === "asc" ? "ascending" : "descending") : "none"}>
                    <button
                      type="button"
                      className={`fm-sort-btn ${sort.field === "name" ? "active" : ""}`}
                      title={t("files.sortByName")}
                      onClick={() => onSort("name")}
                    >
                      <span>{t("files.col.name")}</span>
                      <span className="fm-sort-indicator" aria-hidden>
                        {sort.field === "name" ? (sort.dir === "asc" ? "▲" : "▼") : "⇅"}
                      </span>
                    </button>
                  </th>
                  <th className="fm-col-size">{t("files.col.size")}</th>
                  <th
                    className="fm-col-mtime"
                    aria-sort={sort.field === "mtime" ? (sort.dir === "asc" ? "ascending" : "descending") : "none"}
                  >
                    <button
                      type="button"
                      className={`fm-sort-btn ${sort.field === "mtime" ? "active" : ""}`}
                      title={t("files.sortByMtime")}
                      onClick={() => onSort("mtime")}
                    >
                      <span>{t("files.col.mtime")}</span>
                      <span className="fm-sort-indicator" aria-hidden>
                        {sort.field === "mtime" ? (sort.dir === "asc" ? "▲" : "▼") : "⇅"}
                      </span>
                    </button>
                  </th>
                  <th className="fm-col-type">{t("files.col.type")}</th>
                </tr>
              </thead>
              <tbody>
                {entries.map((entry) => {
                  const checked = selected.has(entry.name);
                  return (
                    <tr
                      key={entry.name}
                      className={checked ? "selected" : ""}
                      draggable
                      onDragStart={(e) => {
                        if (!selected.has(entry.name)) onSelect(entry.name, false);
                        onDragStartPane(e);
                      }}
                      onClick={(e) => onSelect(entry.name, e.ctrlKey || e.metaKey)}
                      onDoubleClick={() => {
                        if (entry.kind === "dir") {
                          onNavigate(joinFsPath(path, entry.name));
                        }
                      }}
                      onContextMenu={(e) => {
                        e.preventDefault();
                        e.stopPropagation();
                        onContextMenu(e.clientX, e.clientY, entry);
                      }}
                    >
                      <td className="fm-col-chk" onClick={(e) => e.stopPropagation()}>
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => onSelect(entry.name, true)}
                        />
                      </td>
                      <td className="fm-col-name">
                        <span className="fm-entry-name">
                          <FileEntryIcon entry={entry} size={16} />
                          <span className="ellipsis">{entry.name}</span>
                        </span>
                      </td>
                      <td className="fm-col-size">{entry.kind === "dir" ? "—" : formatBytes(entry.size)}</td>
                      <td className="fm-col-mtime">{formatMtime(entry.mtime)}</td>
                      <td className="fm-col-type">{t(`files.kind.${entry.kind}` as const)}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
          {loadingMore && <div className="fm-load-more">{t("files.loadMore")}</div>}
        </div>
      </div>

      {dropActive && <div className="fm-drop-overlay">{dropHint}</div>}
    </div>
  );
}
