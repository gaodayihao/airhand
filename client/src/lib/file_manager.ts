import {
  api,
  type FileRateLimit,
  type FsConflict,
  type FsEntry,
  type FsError,
  type FsEvent,
  type FsRequest,
  type FsRoot,
  type FsTransferState,
  type LocalFsProgress,
  type TransferDirection,
} from "./api";
import {
  DEFAULT_FILE_SORT,
  nextFileSort,
  type FileSort,
  type FileSortField,
} from "./file_picker_utils";
import { t } from "./i18n";
import { fsErrorText } from "./messages";

export interface TransferResumeSpec {
  direction: TransferDirection;
  paths: string[];
  destDir: string;
  conflict: FsConflict;
}

export interface TransferJob {
  jobId: number;
  direction: TransferDirection;
  fileName: string;
  destDir: string;
  doneFiles: number;
  totalFiles: number;
  doneBytes: number;
  totalBytes: number;
  speedBps: number;
  state: FsTransferState;
  error?: FsError | null;
  detail?: string | null;
  updatedAt: number;
  resumeSpec?: TransferResumeSpec;
}

type PendingEntry =
  | { kind: "roots"; resolve: (roots: FsRoot[]) => void; reject: (err: Error) => void }
  | {
      kind: "dir";
      resolve: (ev: Extract<FsEvent, { type: "dirPage" }>) => void;
      reject: (err: Error) => void;
    }
  | { kind: "op"; resolve: () => void; reject: (err: Error) => void }
  | {
      kind: "download";
      resolve: (ev: Extract<FsEvent, { type: "downloadPrepared" }>) => void;
      reject: (err: Error) => void;
    };

const REQUEST_TIMEOUT_MS = 30_000;

export function joinFsPath(dir: string, name: string): string {
  if (!dir) return name;
  if (dir.endsWith("\\") || dir.endsWith("/")) return `${dir}${name}`;
  const sep = dir.includes("\\") || /^[A-Za-z]:/.test(dir) ? "\\" : "/";
  return `${dir}${sep}${name}`;
}

export function pickDefaultRoot(roots: FsRoot[]): FsRoot | undefined {
  return (
    roots.find((r) => r.kind === "desktop") ??
    roots.find((r) => r.kind === "home") ??
    roots.find((r) => r.kind === "downloads") ??
    roots[0]
  );
}

export class FileManagerController {
  sid: number | null = null;
  version = 0;
  private listeners = new Set<() => void>();
  private disposed = false;
  private unsubLocalProgress: (() => void) | null = null;

  localRoots: FsRoot[] = [];
  localPath = "";
  localParent: string | null = null;
  localEntries: FsEntry[] = [];
  localCursor: string | null = null;
  localTotal = 0;
  localLoading = false;
  localLoadingMore = false;
  localError: string | null = null;
  localSelected = new Set<string>();
  localHistory: string[] = [];

  remoteRoots: FsRoot[] = [];
  remotePath = "";
  remoteParent: string | null = null;
  remoteEntries: FsEntry[] = [];
  remoteCursor: string | null = null;
  remoteTotal = 0;
  remoteLoading = false;
  remoteLoadingMore = false;
  remoteError: string | null = null;
  remoteSelected = new Set<string>();
  remoteHistory: string[] = [];

  search = "";
  localSort: FileSort = DEFAULT_FILE_SORT;
  remoteSort: FileSort = DEFAULT_FILE_SORT;
  rateLimit: FileRateLimit = "auto";
  conflict: FsConflict = "rename";
  jobs: TransferJob[] = [];

  private nextReq = 1;
  private pending = new Map<number, { entry: PendingEntry; timer: ReturnType<typeof setTimeout> }>();
  private activeLocalNav = 0;
  private activeRemoteNav = 0;
  private localInitialized = false;
  private pendingResume: Array<{ oldJobId: number } & TransferResumeSpec> = [];

  constructor() {
    this.unsubLocalProgress = api.onLocalFsProgress?.((ev) => this.onLocalProgress(ev)) ?? null;
  }

  subscribe = (fn: () => void) => {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  };

  getVersion = () => this.version;

  get activeTransferCount(): number {
    let count = 0;
    for (const j of this.jobs) if (j.state === "active") count++;
    return count;
  }

  private emit() {
    this.version++;
    for (const l of this.listeners) l();
  }

  attachSession(sid: number | null) {
    if (this.disposed) return;
    if (this.sid === sid) return;
    this.sid = sid;
    this.rejectAllPending(new Error(t("common.disconnected")));
    if (sid === null) {
      this.remoteLoading = false;
      this.remoteLoadingMore = false;
      if (this.jobs.some((j) => j.state === "active")) {
        const now = Date.now();
        this.jobs = this.jobs.map((j) => {
          if (j.state !== "active") return j;
          if (j.resumeSpec) {
            if (!this.pendingResume.some((p) => p.oldJobId === j.jobId)) {
              this.pendingResume.push({ oldJobId: j.jobId, ...j.resumeSpec });
            }
            return { ...j, speedBps: 0, updatedAt: now };
          }
          return { ...j, state: "failed", error: "io", speedBps: 0, updatedAt: now };
        });
      }
      this.emit();
      return;
    }
    void this.initLocal();
    void this.initRemote();
    if (this.rateLimit !== "auto") {
      void api.fsSetRateLimit?.(sid, this.rateLimit).catch(() => {});
    }
    if (this.pendingResume.length > 0) {
      const toResume = this.pendingResume.splice(0);
      void this.resumeInterruptedJobs(sid, toResume);
    }
  }

  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    this.pendingResume = [];
    this.unsubLocalProgress?.();
    this.unsubLocalProgress = null;
    this.rejectAllPending(new Error("disposed"));
    this.listeners.clear();
  }

  setSearch(search: string) {
    if (this.search === search) return;
    this.search = search;
    this.emit();
  }

  toggleLocalSort(field: FileSortField) {
    this.localSort = nextFileSort(this.localSort, field);
    this.emit();
  }

  toggleRemoteSort(field: FileSortField) {
    this.remoteSort = nextFileSort(this.remoteSort, field);
    this.emit();
  }

  setConflict(conflict: FsConflict) {
    if (this.conflict === conflict) return;
    this.conflict = conflict;
    this.emit();
  }

  async setRateLimit(limit: FileRateLimit): Promise<void> {
    this.rateLimit = limit;
    this.emit();
    if (this.sid !== null) {
      await api.fsSetRateLimit(this.sid, limit);
    }
  }

  // ───────────────────────── 选择状态 ─────────────────────────

  toggleLocalSelect(name: string, multi: boolean) {
    if (!multi) {
      const hadOnly = this.localSelected.size === 1 && this.localSelected.has(name);
      this.localSelected = hadOnly ? new Set() : new Set([name]);
    } else {
      const next = new Set(this.localSelected);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      this.localSelected = next;
    }
    this.emit();
  }

  setLocalSelection(names: Iterable<string>) {
    this.localSelected = new Set(names);
    this.emit();
  }

  selectAllLocal() {
    this.localSelected = new Set(this.localEntries.map((e) => e.name));
    this.emit();
  }

  clearLocalSelection() {
    if (this.localSelected.size === 0) return;
    this.localSelected = new Set();
    this.emit();
  }

  toggleRemoteSelect(name: string, multi: boolean) {
    if (!multi) {
      const hadOnly = this.remoteSelected.size === 1 && this.remoteSelected.has(name);
      this.remoteSelected = hadOnly ? new Set() : new Set([name]);
    } else {
      const next = new Set(this.remoteSelected);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      this.remoteSelected = next;
    }
    this.emit();
  }

  setRemoteSelection(names: Iterable<string>) {
    this.remoteSelected = new Set(names);
    this.emit();
  }

  selectAllRemote() {
    this.remoteSelected = new Set(this.remoteEntries.map((e) => e.name));
    this.emit();
  }

  clearRemoteSelection() {
    if (this.remoteSelected.size === 0) return;
    this.remoteSelected = new Set();
    this.emit();
  }

  selectedLocalPaths(): string[] {
    if (!this.localPath) return [];
    return [...this.localSelected].map((name) => joinFsPath(this.localPath, name));
  }

  selectedRemotePaths(): string[] {
    if (!this.remotePath) return [];
    return [...this.remoteSelected].map((name) => joinFsPath(this.remotePath, name));
  }

  // ───────────────────────── 本机浏览与操作 ─────────────────────────

  async initLocal(): Promise<void> {
    if (this.localInitialized && this.localRoots.length > 0) return;
    try {
      const { roots } = await api.fsListLocalRoots();
      if (this.disposed) return;
      this.localRoots = roots;
      this.localInitialized = true;
      if (!this.localPath) {
        const def = pickDefaultRoot(roots);
        if (def) {
          await this.navigateLocal(def.path, false);
          return;
        }
      }
      this.emit();
    } catch (e) {
      if (this.disposed) return;
      this.localError = e instanceof Error ? e.message : String((e as { detail?: string })?.detail ?? t("fsError.io"));
      this.emit();
    }
  }

  async navigateLocal(path: string, pushHistory = true): Promise<void> {
    const token = ++this.activeLocalNav;
    if (pushHistory && this.localPath && this.localPath !== path) {
      this.localHistory = [...this.localHistory.slice(-29), this.localPath];
    }
    this.localLoading = true;
    this.localLoadingMore = false;
    this.localError = null;
    this.localSelected = new Set();
    this.emit();
    try {
      const page = await api.fsListLocalDir(path, null);
      if (this.disposed || token !== this.activeLocalNav) return;
      this.localPath = page.path;
      this.localParent = page.parent ?? null;
      this.localEntries = page.entries;
      this.localCursor = page.nextCursor ?? null;
      this.localTotal = page.total;
      this.localLoading = false;
      this.emit();
    } catch (e) {
      if (this.disposed || token !== this.activeLocalNav) return;
      this.localLoading = false;
      this.localError = extractCallError(e);
      this.emit();
    }
  }

  async loadMoreLocal(): Promise<void> {
    if (!this.localCursor || this.localLoading || this.localLoadingMore || !this.localPath) return;
    const token = this.activeLocalNav;
    const cursor = this.localCursor;
    const path = this.localPath;
    this.localLoadingMore = true;
    this.emit();
    try {
      const page = await api.fsListLocalDir(path, cursor);
      if (this.disposed || token !== this.activeLocalNav) return;
      this.localEntries = [...this.localEntries, ...page.entries];
      this.localCursor = page.nextCursor ?? null;
      this.localTotal = page.total;
      this.localLoadingMore = false;
      this.emit();
    } catch {
      if (this.disposed || token !== this.activeLocalNav) return;
      this.localLoadingMore = false;
      this.emit();
    }
  }

  refreshLocal(): Promise<void> {
    if (!this.localPath) return this.initLocal();
    return this.navigateLocal(this.localPath, false);
  }

  localBack(): Promise<void> {
    const prev = this.localHistory.pop();
    if (!prev) return Promise.resolve();
    return this.navigateLocal(prev, false);
  }

  localUp(): Promise<void> {
    if (!this.localParent) return Promise.resolve();
    return this.navigateLocal(this.localParent, true);
  }

  async mkdirLocal(name: string): Promise<void> {
    if (!this.localPath) return;
    await api.fsLocalMkdir(this.localPath, name);
    await this.refreshLocal();
  }

  async renameLocal(path: string, newName: string): Promise<void> {
    await api.fsLocalRename(path, newName);
    await this.refreshLocal();
  }

  async deleteLocal(paths: string[]): Promise<void> {
    if (paths.length === 0) return;
    await api.fsLocalDelete(paths);
    this.localSelected = new Set();
    await this.refreshLocal();
  }

  // ───────────────────────── 远端浏览与操作 ─────────────────────────

  async initRemote(): Promise<void> {
    if (this.sid === null) return;
    try {
      const roots = await this.sendRoots();
      if (this.disposed) return;
      this.remoteRoots = roots;
      const keepExisting = this.remotePath && roots.length > 0;
      const target = keepExisting ? this.remotePath : pickDefaultRoot(roots)?.path;
      if (target) {
        await this.navigateRemote(target, false);
      } else {
        this.emit();
      }
    } catch (e) {
      if (this.disposed) return;
      this.remoteError = e instanceof Error ? e.message : String(e);
      this.emit();
    }
  }

  async navigateRemote(path: string, pushHistory = true): Promise<void> {
    if (this.sid === null) return;
    const token = ++this.activeRemoteNav;
    if (pushHistory && this.remotePath && this.remotePath !== path) {
      this.remoteHistory = [...this.remoteHistory.slice(-29), this.remotePath];
    }
    this.remoteLoading = true;
    this.remoteLoadingMore = false;
    this.remoteError = null;
    this.remoteSelected = new Set();
    this.emit();
    try {
      const page = await this.sendListDir(path, null);
      if (this.disposed || token !== this.activeRemoteNav) return;
      if (page.error) {
        this.remoteLoading = false;
        this.remoteError = fsErrorText(page.error, page.detail);
        this.emit();
        return;
      }
      this.remotePath = page.path;
      this.remoteParent = page.parent ?? null;
      this.remoteEntries = page.entries;
      this.remoteCursor = page.nextCursor ?? null;
      this.remoteTotal = page.total;
      this.remoteLoading = false;
      this.emit();
    } catch (e) {
      if (this.disposed || token !== this.activeRemoteNav) return;
      this.remoteLoading = false;
      this.remoteError = e instanceof Error ? e.message : String(e);
      this.emit();
    }
  }

  async loadMoreRemote(): Promise<void> {
    if (this.sid === null || !this.remoteCursor || this.remoteLoading || this.remoteLoadingMore || !this.remotePath) return;
    const token = this.activeRemoteNav;
    const cursor = this.remoteCursor;
    const path = this.remotePath;
    this.remoteLoadingMore = true;
    this.emit();
    try {
      const page = await this.sendListDir(path, cursor);
      if (this.disposed || token !== this.activeRemoteNav) return;
      if (!page.error) {
        this.remoteEntries = [...this.remoteEntries, ...page.entries];
        this.remoteCursor = page.nextCursor ?? null;
        this.remoteTotal = page.total;
      }
      this.remoteLoadingMore = false;
      this.emit();
    } catch {
      if (this.disposed || token !== this.activeRemoteNav) return;
      this.remoteLoadingMore = false;
      this.emit();
    }
  }

  refreshRemote(): Promise<void> {
    if (!this.remotePath) return this.initRemote();
    return this.navigateRemote(this.remotePath, false);
  }

  remoteBack(): Promise<void> {
    const prev = this.remoteHistory.pop();
    if (!prev) return Promise.resolve();
    return this.navigateRemote(prev, false);
  }

  remoteUp(): Promise<void> {
    if (!this.remoteParent) return Promise.resolve();
    return this.navigateRemote(this.remoteParent, true);
  }

  async mkdirRemote(name: string): Promise<void> {
    if (!this.remotePath) return;
    await this.sendOp((req) => ({ type: "mkdir", req, parent: this.remotePath, name }));
    await this.refreshRemote();
  }

  async renameRemote(path: string, newName: string): Promise<void> {
    await this.sendOp((req) => ({ type: "rename", req, path, newName }));
    await this.refreshRemote();
  }

  async deleteRemote(paths: string[]): Promise<void> {
    if (paths.length === 0) return;
    await this.sendOp((req) => ({ type: "delete", req, paths }));
    this.remoteSelected = new Set();
    await this.refreshRemote();
  }

  // ───────────────────────── 传输（上传 / 下载 / 取消） ─────────────────────────

  defaultRemoteUploadDir(): string | null {
    if (this.remotePath) return this.remotePath;
    return pickDefaultRoot(this.remoteRoots)?.path ?? null;
  }

  async ensureRemoteRoots(): Promise<string | null> {
    if (this.remotePath) return this.remotePath;
    if (this.remoteRoots.length === 0 && this.sid !== null) {
      try {
        this.remoteRoots = await this.sendRoots();
      } catch {
        return null;
      }
    }
    return pickDefaultRoot(this.remoteRoots)?.path ?? null;
  }

  async uploadPaths(
    localPaths: string[],
    destDir = this.remotePath,
    conflict: FsConflict = this.conflict,
  ): Promise<number> {
    if (this.sid === null) throw new Error(t("common.disconnected"));
    if (!destDir) throw new Error(t("files.noDestDir"));
    if (localPaths.length === 0) return 0;

    const sid = this.sid;
    // 先让被控端登记目标目录和冲突策略并等待确认，避免与 Bulk 通道上的受管 Offer 竞态
    await this.sendOp((req) => ({ type: "prepareUpload", req, destDir, conflict }));
    const { jobId, totalFiles, totalBytes } = await api.fsUploadFromLocal(sid, destDir, localPaths, conflict);
    const firstName = localPaths[0].split(/[\\/]/).filter(Boolean).pop() ?? localPaths[0];
    this.upsertJob({
      jobId,
      direction: "send",
      fileName: localPaths.length > 1 ? `${firstName} (+${localPaths.length - 1})` : firstName,
      destDir,
      doneFiles: 0,
      totalFiles,
      doneBytes: 0,
      totalBytes,
      speedBps: 0,
      state: "active",
      updatedAt: Date.now(),
      resumeSpec: { direction: "send", paths: [...localPaths], destDir, conflict },
    });
    return jobId;
  }

  async downloadPaths(
    remotePaths: string[],
    destDir = this.localPath,
    conflict: FsConflict = this.conflict,
  ): Promise<number> {
    if (this.sid === null) throw new Error(t("common.disconnected"));
    if (!destDir) throw new Error(t("files.noDestDir"));
    if (remotePaths.length === 0) return 0;

    const sid = this.sid;
    const prep = await this.sendPrepareDownload(remotePaths);
    if (prep.error) {
      throw new Error(fsErrorText(prep.error, prep.detail));
    }
    const { jobId } = await api.fsDownloadToLocal(sid, prep.clip, destDir, conflict);
    const firstName = remotePaths[0].split(/[\\/]/).filter(Boolean).pop() ?? remotePaths[0];
    this.upsertJob({
      jobId,
      direction: "receive",
      fileName: remotePaths.length > 1 ? `${firstName} (+${remotePaths.length - 1})` : firstName,
      destDir,
      doneFiles: 0,
      totalFiles: prep.totalFiles,
      doneBytes: 0,
      totalBytes: prep.totalBytes,
      speedBps: 0,
      state: "active",
      updatedAt: Date.now(),
      resumeSpec: { direction: "receive", paths: [...remotePaths], destDir, conflict },
    });
    return jobId;
  }

  private async resumeInterruptedJobs(
    expectedSid: number,
    list: Array<{ oldJobId: number } & TransferResumeSpec>,
  ): Promise<void> {
    for (let i = 0; i < list.length; i++) {
      const spec = list[i];
      if (this.disposed || this.sid !== expectedSid) {
        for (let j = i; j < list.length; j++) {
          const rest = list[j];
          if (!this.pendingResume.some((p) => p.oldJobId === rest.oldJobId)) {
            this.pendingResume.push(rest);
          }
        }
        return;
      }
      const prevJob = this.jobs.find((j) => j.jobId === spec.oldJobId);
      if (prevJob) {
        this.jobs = this.jobs.filter((j) => j.jobId !== spec.oldJobId);
        this.emit();
      }
      try {
        if (spec.direction === "send") {
          await this.uploadPaths(spec.paths, spec.destDir, spec.conflict);
        } else {
          await this.downloadPaths(spec.paths, spec.destDir, spec.conflict);
        }
      } catch (e) {
        if (this.disposed) return;
        const firstName = spec.paths[0]?.split(/[\\/]/).filter(Boolean).pop() ?? spec.paths[0] ?? "";
        const displayName = spec.paths.length > 1 ? `${firstName} (+${spec.paths.length - 1})` : firstName;
        if (this.sid !== expectedSid) {
          this.upsertJob({
            jobId: spec.oldJobId,
            direction: spec.direction,
            fileName: prevJob?.fileName || displayName,
            destDir: spec.destDir,
            doneFiles: prevJob?.doneFiles ?? 0,
            totalFiles: prevJob?.totalFiles ?? 0,
            doneBytes: prevJob?.doneBytes ?? 0,
            totalBytes: prevJob?.totalBytes ?? 0,
            speedBps: 0,
            state: "active",
            updatedAt: Date.now(),
            resumeSpec: {
              direction: spec.direction,
              paths: spec.paths,
              destDir: spec.destDir,
              conflict: spec.conflict,
            },
          });
          if (!this.pendingResume.some((p) => p.oldJobId === spec.oldJobId)) {
            this.pendingResume.push(spec);
          }
        } else {
          this.upsertJob({
            jobId: spec.oldJobId,
            direction: spec.direction,
            fileName: prevJob?.fileName || displayName,
            destDir: spec.destDir,
            doneFiles: prevJob?.doneFiles ?? 0,
            totalFiles: prevJob?.totalFiles ?? 0,
            doneBytes: prevJob?.doneBytes ?? 0,
            totalBytes: prevJob?.totalBytes ?? 0,
            speedBps: 0,
            state: "failed",
            error: "io",
            detail: extractCallError(e),
            updatedAt: Date.now(),
          });
        }
      }
    }
  }

  async cancelJob(jobId: number): Promise<void> {
    this.pendingResume = this.pendingResume.filter((p) => p.oldJobId !== jobId);
    if (this.sid === null) {
      const idx = this.jobs.findIndex((j) => j.jobId === jobId);
      if (idx >= 0 && this.jobs[idx].state === "active") {
        const next = [...this.jobs];
        next[idx] = {
          ...next[idx],
          state: "cancelled",
          speedBps: 0,
          updatedAt: Date.now(),
        };
        this.jobs = next;
        this.emit();
      }
      return;
    }
    await api.fsCancelJob(this.sid, jobId);
  }

  clearCompletedJobs() {
    this.jobs = this.jobs.filter((j) => j.state === "active");
    this.emit();
  }

  // ───────────────────────── 事件处理 ─────────────────────────

  handleFsEvent(ev: FsEvent) {
    if (this.disposed) return;
    switch (ev.type) {
      case "roots": {
        const p = this.takePending(ev.req);
        if (p?.kind === "roots") {
          if (ev.error) p.reject(new Error(fsErrorText(ev.error, ev.detail)));
          else p.resolve(ev.roots);
        }
        return;
      }
      case "dirPage": {
        const p = this.takePending(ev.req);
        if (p?.kind === "dir") p.resolve(ev);
        return;
      }
      case "opResult": {
        const p = this.takePending(ev.req);
        if (p?.kind === "op") {
          if (ev.ok) p.resolve();
          else p.reject(new Error(fsErrorText(ev.error, ev.detail)));
        }
        return;
      }
      case "downloadPrepared": {
        const p = this.takePending(ev.req);
        if (p?.kind === "download") p.resolve(ev);
        return;
      }
      case "uploadProgress": {
        const prev = this.jobs.find((j) => j.jobId === ev.jobId);
        this.upsertJob({
          jobId: ev.jobId,
          direction: "send",
          fileName: ev.fileName || prev?.fileName || "",
          destDir: prev?.destDir ?? this.remotePath,
          doneFiles: ev.doneFiles,
          totalFiles: ev.totalFiles,
          doneBytes: ev.doneBytes,
          totalBytes: ev.totalBytes,
          speedBps: ev.speedBps,
          state: ev.state,
          error: ev.error,
          updatedAt: Date.now(),
        });
        if (ev.state === "completed" && (!prev?.destDir || prev.destDir === this.remotePath)) {
          void this.refreshRemote();
        }
        return;
      }
      case "rateLimitState":
        this.rateLimit = ev.limit;
        this.emit();
        return;
    }
  }

  private onLocalProgress(ev: LocalFsProgress) {
    if (this.disposed || this.sid === null || ev.sid !== this.sid) return;
    const prev = this.jobs.find((j) => j.jobId === ev.jobId);
    this.upsertJob({
      jobId: ev.jobId,
      direction: ev.direction,
      fileName: ev.fileName || prev?.fileName || "",
      destDir: ev.destDir || prev?.destDir || this.localPath,
      doneFiles: ev.doneFiles,
      totalFiles: ev.totalFiles,
      doneBytes: ev.doneBytes,
      totalBytes: ev.totalBytes,
      speedBps: ev.speedBps,
      state: ev.state,
      error: ev.error,
      detail: ev.detail,
      updatedAt: Date.now(),
    });
    if (ev.state === "completed" && (!ev.destDir || ev.destDir === this.localPath)) {
      void this.refreshLocal();
    }
  }

  private upsertJob(job: TransferJob) {
    const idx = this.jobs.findIndex((j) => j.jobId === job.jobId);
    if (idx >= 0) {
      const next = [...this.jobs];
      next[idx] = { ...next[idx], ...job };
      this.jobs = next;
    } else {
      this.jobs = [job, ...this.jobs].slice(0, 50);
    }
    this.emit();
  }

  // ───────────────────────── 请求配对 ─────────────────────────

  private sendRoots(): Promise<FsRoot[]> {
    return this.request((req) => ({ type: "listRoots", req }), "roots");
  }

  private sendListDir(path: string, cursor: string | null): Promise<Extract<FsEvent, { type: "dirPage" }>> {
    return this.request((req) => ({ type: "listDir", req, path, cursor }), "dir");
  }

  private sendOp(build: (req: number) => FsRequest): Promise<void> {
    return this.request(build, "op").then(() => undefined);
  }

  private sendPrepareDownload(paths: string[]): Promise<Extract<FsEvent, { type: "downloadPrepared" }>> {
    return this.request((req) => ({ type: "prepareDownload", req, paths }), "download");
  }

  private request<K extends PendingEntry["kind"]>(
    build: (req: number) => FsRequest,
    kind: K,
  ): Promise<Extract<PendingEntry, { kind: K }> extends { resolve: (v: infer R) => void } ? R : never> {
    const sid = this.sid;
    if (sid === null) return Promise.reject(new Error(t("common.disconnected")));
    const req = this.nextReq++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(req);
        reject(new Error(t("problem.serverTimeout")));
      }, REQUEST_TIMEOUT_MS);
      const entry = { kind, resolve, reject } as PendingEntry;
      this.pending.set(req, { entry, timer });
      api.command({ cmd: "fileManager", sid, req: build(req) }).catch((e) => {
        const p = this.takePending(req);
        if (p) p.reject(new Error(extractCallError(e)));
      });
    });
  }

  private takePending(req: number): PendingEntry | null {
    const item = this.pending.get(req);
    if (!item) return null;
    this.pending.delete(req);
    clearTimeout(item.timer);
    return item.entry;
  }

  private rejectAllPending(err: Error) {
    for (const [req, item] of this.pending) {
      clearTimeout(item.timer);
      item.entry.reject(err);
      this.pending.delete(req);
    }
  }
}

function extractCallError(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === "object" && e !== null) {
    const p = e as { kind?: string; detail?: string };
    if (p.kind === "failed" && p.detail) return p.detail;
    if (p.kind) return p.kind;
  }
  return String(e);
}
