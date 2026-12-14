// 无画面独立文件传输会话（fileTransfer: true）：不采屏、不采音、不触发隐私屏，直接建立双栏文件管理器会话。
import {
  api,
  toProblem,
  type Platform,
  type Problem,
  type ResumeToken,
  type SavedDevice,
  type SessionEvent,
} from "./api";
import { ConnectionAttempt } from "./connection-attempt";
import { FileManagerController } from "./file_manager";
import type { SessionState } from "./session";
import { store } from "./store";

const NO_SERVER_RETRY_MS = 5_000;
const WAIT_CHECK_MS = 60_000;
const MAX_RETRIES = 30;
const GIVE_UP = new Set<Problem["kind"]>([
  "codeNotFound",
  "rateLimited",
  "invalidCode",
  "kicked",
  "hostKeyChanged",
  "pairingRequired",
  "pairingFailed",
  "pairingUnavailable",
  "peerIncompatible",
  "terminalUnavailable",
  "fileTransferUnavailable",
]);
const NO_SERVER = new Set<Problem["kind"]>(["notConnected", "serverLost", "serverUnreachable", "consoleLost"]);

let nextId = 1;

export class FileSession {
  readonly kind = "files" as const;
  readonly id = `f${nextId++}`;
  readonly code: string;
  readonly fm = new FileManagerController();

  state: SessionState = "connecting";
  closedReason: Problem | null = null;
  sid: number | null = null;
  hostName = "";
  hostOs = "";
  hostPlatform: Platform | null = null;
  hostKey: string | null = null;
  safety: string | null = null;
  rttMs: number | null = null;
  retries = 0;

  onConnected: ((s: FileSession) => void) | null = null;

  version = 0;
  private listeners = new Set<() => void>();
  private readonly codeNum: number;
  private readonly attempt = new ConnectionAttempt();
  private disposed = false;
  private retryTimer: number | undefined;
  private resume: ResumeToken | null = null;
  private pairing: string | null = null;
  private connectedOnce = false;
  private attemptAt = 0;
  private onlineAt = -1;
  private unsubFm: () => void;

  constructor(code: string, saved?: Pick<SavedDevice, "resume" | "name" | "os" | "hostKey">, pairing?: string | null) {
    this.code = code;
    this.codeNum = Number(code.replace(/\D/g, ""));
    if (saved) {
      this.resume = saved.resume;
      this.hostName = saved.name;
      this.hostOs = saved.os;
      this.hostKey = saved.hostKey ?? null;
    }
    this.pairing = pairing ?? null;
    this.unsubFm = this.fm.subscribe(() => this.emit());
  }

  subscribe = (fn: () => void) => {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  };

  getVersion = () => this.version;

  private emit() {
    this.version++;
    for (const l of this.listeners) l();
  }

  private async start(): Promise<void> {
    const gen = this.attempt.begin();
    const onEvent = (ev: SessionEvent) => {
      if (this.attempt.accepts(gen)) this.onEvent(ev);
    };
    this.attemptAt = performance.now();
    let info;
    try {
      info = await api.connect(
        this.code,
        {
          resume: this.resume,
          hostKey: this.hostKey,
          pairing: this.pairing,
          settings: { fps: 30, bitrateKbps: 4000, maxShort: 1080, adaptive: true, codec: "h264" },
          audio: false,
          fileTransfer: true,
          pathMode: store.get().pathMode,
        },
        null,
        onEvent,
        false,
      );
    } catch (e) {
      if (!this.attempt.accepts(gen) || this.disposed) return;
      throw e;
    } finally {
      this.attempt.finish(gen);
    }
    if (!this.attempt.accepts(gen) || this.disposed) {
      void api.command({ cmd: "disconnect", sid: info.sid }).catch(() => {});
      return;
    }
    this.resume = info.resume;
    this.hostKey = info.hostKey;
    this.safety = info.safety;
    this.pairing = null;
    this.connectedOnce = true;
    this.sid = info.sid;
    this.hostName = info.hostName;
    this.hostOs = info.hostOs;
    this.retries = 0;
    this.closedReason = null;
    this.state = "live";
    this.fm.attachSession(info.sid);
    this.emit();
    this.onConnected?.(this);
  }

  private async connect(): Promise<void> {
    try {
      await this.start();
    } catch (e) {
      if (toProblem(e).kind !== "kicked" || this.resume === null || this.disposed) throw e;
      this.resume = null;
      if (this.connectedOnce) throw e;
      await this.start();
    }
  }

  async open(): Promise<void> {
    try {
      await this.connect();
    } catch (e) {
      const p = toProblem(e);
      if (p.kind !== "hostOffline" || this.disposed) throw e;
      this.scheduleRetry(p);
    }
  }

  get resumeToken(): ResumeToken | null {
    return this.resume;
  }

  private scheduleRetry(reason: Problem | null) {
    if (this.disposed) return;
    this.sid = null;
    this.fm.attachSession(null);
    this.closedReason = reason;
    clearTimeout(this.retryTimer);
    const kind = reason?.kind;
    let delay: number;
    if (kind === "hostOffline") {
      this.state = "waiting";
      this.retries = 0;
      delay = this.onlineAt >= this.attemptAt ? 0 : WAIT_CHECK_MS;
    } else if (kind && GIVE_UP.has(kind)) {
      this.state = "closed";
      this.emit();
      return;
    } else if (kind && NO_SERVER.has(kind)) {
      this.state = "reconnecting";
      delay = NO_SERVER_RETRY_MS;
    } else {
      if (this.retries >= MAX_RETRIES) {
        this.state = "closed";
        this.emit();
        return;
      }
      this.state = "reconnecting";
      delay = Math.min(1000 * 2 ** Math.min(this.retries, 3), 8000);
      this.retries++;
    }
    this.emit();
    this.retryTimer = window.setTimeout(() => this.retryNow(), delay);
  }

  private retryNow() {
    clearTimeout(this.retryTimer);
    this.retryTimer = undefined;
    if (this.disposed || this.attempt.attempting) return;
    this.connect().catch((e) => this.scheduleRetry(toProblem(e)));
  }

  hostOnline(code: number) {
    if (code !== this.codeNum || this.disposed) return;
    this.onlineAt = performance.now();
    if (this.state === "waiting") this.retryNow();
  }

  serverConnected() {
    const kind = this.closedReason?.kind;
    if (this.state === "waiting" || (this.state === "reconnecting" && kind && NO_SERVER.has(kind))) this.retryNow();
  }

  pairWith(pairing: string) {
    this.pairing = pairing.replace(/\D/g, "");
    this.reconnect();
  }

  reconnect() {
    if (this.disposed) return;
    this.retries = 0;
    this.state = "reconnecting";
    this.emit();
    this.retryNow();
  }

  dispose() {
    this.disposed = true;
    this.attempt.invalidate();
    clearTimeout(this.retryTimer);
    this.unsubFm();
    this.fm.dispose();
    if (this.sid !== null) {
      void api.command({ cmd: "disconnect", sid: this.sid }).catch(() => {});
    }
    this.sid = null;
    this.state = "closed";
    this.emit();
  }

  private onEvent(ev: SessionEvent) {
    switch (ev.type) {
      case "hello":
        this.hostName = ev.hostname;
        this.hostOs = ev.os;
        this.hostPlatform = ev.platform;
        break;
      case "stats":
        this.rttMs = ev.rttMs;
        break;
      case "fileManager":
        this.fm.handleFsEvent(ev.event);
        return;
      case "closed":
        if (this.disposed) return;
        this.attempt.invalidate();
        clearTimeout(this.retryTimer);
        if (ev.retry) {
          this.scheduleRetry(ev.reason);
        } else {
          this.sid = null;
          this.fm.attachSession(null);
          this.closedReason = ev.reason;
          if (ev.reason.kind === "codeChanged" || ev.reason.kind === "kicked") this.resume = null;
          this.state = "closed";
          this.emit();
        }
        return;
    }
    this.emit();
  }

  setVisible(_v: boolean) {}
  setForeground(_f: boolean) {}
  focus() {}
}
