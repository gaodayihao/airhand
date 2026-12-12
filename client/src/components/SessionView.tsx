import {
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { closeTab, fmtCode, toggleFullscreen } from "../lib/actions";
import { api } from "../lib/api";
import { t, useT } from "../lib/i18n";
import { LocalFiles } from "../lib/files";
import { noticeText, problemText, sessionStateText } from "../lib/messages";
import type { RemoteSession } from "../lib/session";
import { store, useSession, useSessionTitle, useStore, type Session } from "../lib/store";
import { type ControlSub, ControlCenter, StatusBadges } from "./ControlCenter";
import { DisplayTabBar } from "./DisplayTabBar";
import { FileManagerView } from "./FileManagerView";
import { IconChevron, IconExpand, IconFolder, IconRefresh, IconShrink, IconWarn } from "./Icons";
import { Dropdown } from "./Popover";
import { SignalButton } from "./SignalPopover";

/** 把会话的 canvas 挂到当前位置（同一时刻只会挂在一个地方） */
export function CanvasHost({ s, interactive }: { s: RemoteSession; interactive: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  const scrollStyle = useStore((st) => st.scrollStyle);
  useLayoutEffect(() => {
    const el = ref.current!;
    s.attach(el);
    s.setInteractive(interactive);
    if (interactive) s.focus();
    return () => {
      s.setInteractive(false);
      s.detach();
    };
  }, [s, interactive]);
  const native = interactive && s.scaleMode === "native";
  // 自动滚动、边缘滚动时不显示滚动条（见 scroll-style.ts）
  return <div ref={ref} className={`canvas-host ${native ? "native" : ""} ${native && s.zoom === 1 && scrollStyle !== "bar" ? "auto-scroll" : ""}`} />;
}

/** 控制中心、信号详情、全屏时的会话切换器：同一时刻只开一个 */
type Menu = null | "signal" | "control" | "sessions";

/** 第二行的按钮不抓走键盘焦点（同 TitleBar 的 keepFocus），否则远程画面失焦后键盘输入就断了 */
const keepFocus = (e: { preventDefault(): void }) => e.preventDefault();

/** 顶端热区的高度（和 .hot-edge 一致） */
const HOT_EDGE = 6;
/** 鼠标从这个高度以内移出网页，也算移到了顶端（例如 macOS 的菜单栏常驻、带刘海的屏幕，网页顶端上面还有一条） */
const LEAVE_TOP = 48;
/**
 * 工具栏周围这一圈内不收起：跨过热区和工具栏之间的空隙；macOS 上的网页版全屏时鼠标碰到顶端，
 * 系统菜单栏和浏览器的工具栏会滑下来盖住工具栏，鼠标往下移出它们时还在这一圈里
 * （桌面版全屏时菜单栏不出现，见 src-tauri/src/fullscreen.rs）
 */
const KEEP_NEAR = 32;

/**
 * 全屏时悬浮工具栏的显示 / 收起。不用 CSS :hover：macOS 的系统菜单栏盖住顶端时网页就不算悬停了，
 * 工具栏会马上收起。这里只在鼠标明确离开（在网页里移到了工具栏附近以外）时才收起。
 * `win`：工具栏在哪个窗口里（弹出窗口的工具栏也用它，见 PopoutView）
 */
export function useToolbarReveal(active: boolean, toolbar: RefObject<HTMLElement | null>, win: Window = window) {
  // 全屏中切换到别的连接时会重新挂载，这时鼠标还在工具栏上：先显示
  const [revealed, setRevealed] = useState(active);
  const shown = useRef(active);
  useEffect(() => {
    const set = (v: boolean) => {
      shown.current = v;
      setRevealed(v);
    };
    if (!active) {
      set(false);
      return;
    }
    const near = (x: number, y: number) => {
      const r = toolbar.current?.getBoundingClientRect();
      return !!r && x >= r.left - KEEP_NEAR && x <= r.right + KEEP_NEAR && y <= r.bottom + KEEP_NEAR;
    };
    const onPointer = (e: PointerEvent) => {
      // 按着键拖动时（例如把远程的窗口拖到顶端）不弹出；触摸屏点一下顶端也能弹出
      if (e.clientY <= HOT_EDGE && (e.buttons === 0 || e.type === "pointerdown")) set(true);
      else if (shown.current && !near(e.clientX, e.clientY)) set(false);
    };
    const onLeave = (e: MouseEvent) => {
      if (e.relatedTarget) return; // 还在网页里
      set(e.clientY <= LEAVE_TOP && e.buttons === 0);
    };
    const doc = win.document;
    win.addEventListener("pointermove", onPointer);
    win.addEventListener("pointerdown", onPointer);
    doc.addEventListener("mouseout", onLeave);
    return () => {
      win.removeEventListener("pointermove", onPointer);
      win.removeEventListener("pointerdown", onPointer);
      doc.removeEventListener("mouseout", onLeave);
    };
  }, [active, toolbar, win]);
  return revealed;
}

export function SessionView({ s }: { s: RemoteSession }) {
  // 订阅语言切换（文案直接用导入的 t）
  useT();
  useSession(s);
  const immersive = useStore((st) => st.immersive);
  const multi = useStore((st) => st.sessions.length > 1);
  const title = useSessionTitle(s);
  const [menu, setMenu] = useState<Menu>(null);
  /** 控制中心里展开的二级面板 */
  const [sub, setSub] = useState<ControlSub | null>(null);
  /** 有弹出窗口的显示器标签正拖在主窗口的标签栏上（见 Task 4 的 popout-dock-hover） */
  const [dockHover, setDockHover] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  /** 正在往画面上拖文件 */
  const [dropping, setDropping] = useState(false);
  // 对方要求配对码、或者对方的身份变了（要重新配对）时输入的配对码
  const [pairing, setPairing] = useState("");
  const needsPairing =
    s.state === "closed" &&
    (s.closedReason?.kind === "pairingRequired" ||
      s.closedReason?.kind === "pairingFailed" ||
      s.closedReason?.kind === "pairingUnavailable" ||
      s.closedReason?.kind === "hostKeyChanged");
  const toolbarRef = useRef<HTMLElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const revealed = useToolbarReveal(immersive, toolbarRef);
  // 菜单关掉后键盘回到远程画面（例如按 Esc 关掉画质面板后接着打字）
  const closeMenu = useCallback(() => {
    setMenu(null);
    s.focus();
  }, [s]);
  const toggleMenu = (m: Menu) => setMenu((cur) => (cur === m ? null : m));

  useEffect(() => {
    if (!toast) return;
    const t = window.setTimeout(() => setToast(null), 2400);
    return () => clearTimeout(t);
  }, [toast]);

  useEffect(() => {
    const active = s.state === "live" && menu === null && !s.filesDrawerOpen;
    s.reportCanvasFocus("main", active);
    if (!active) {
      return () => s.reportCanvasFocus("main", false);
    }
    const refocus = () => {
      const tag = document.activeElement?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      s.focus();
    };
    s.focus();
    const raf = window.requestAnimationFrame(refocus);
    window.addEventListener("focus", refocus);
    return () => {
      window.cancelAnimationFrame(raf);
      window.removeEventListener("focus", refocus);
      s.reportCanvasFocus("main", false);
    };
  }, [menu, s, s.state, s.filesDrawerOpen]);

  // 桌面版控屏中直接拖入本地文件到远程画面：复用文件管理器的受管通道上传至远端桌面
  useEffect(() => {
    if (api.kind !== "desktop" || s.state !== "live" || s.filesDrawerOpen) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    const inStage = (x: number, y: number) => {
      const el = stageRef.current;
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
          setDropping(inStage(ev.payload.position.x, ev.payload.position.y));
        } else if (ev.payload.type === "leave") {
          setDropping(false);
        } else if (ev.payload.type === "drop") {
          setDropping(false);
          const { paths, position } = ev.payload;
          if (paths.length === 0 || !inStage(position.x, position.y)) return;
          void (async () => {
            const dir = await s.fm.ensureRemoteRoots();
            if (!dir) {
              setToast(t("files.noDestDir"));
              return;
            }
            await s.fm.uploadPaths(paths, dir);
            setToast(t("files.desktopDropped", { n: paths.length, dir }));
          })().catch((e) => setToast(e instanceof Error ? e.message : String(e)));
        }
      })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      setDropping(false);
      unlisten?.();
    };
  }, [s, s.state, s.filesDrawerOpen]);

  useEffect(() => {
    return api.keyboardHook?.onSuspended(({ suspended }) => {
      setToast(t(suspended ? "session.hookSuspended" : "session.hookResumed"));
    });
  }, []);

  // 第一次锁定鼠标时（自动模式里被控端隐藏光标、进入游戏模式）提示怎么放开：
  // 全屏时 Esc 发给了对方，指针也碰不到顶端叫出工具栏
  const pointerLocked = s.pointerLocked;
  const lockHinted = useRef(false);
  useEffect(() => {
    if (!pointerLocked || lockHinted.current) return;
    lockHinted.current = true;
    setToast(t("session.mouseLocked"));
  }, [pointerLocked]);

  // 上报第二行热区给 Rust，供弹出窗口拖回时判断是否命中；收起的全屏工具栏不算热区
  useEffect(() => {
    const popouts = api.popouts;
    if (!popouts) return;
    const report = () => {
      const el = toolbarRef.current;
      if (!el || (immersive && !revealed)) {
        void popouts.setDockHotzone(null).catch(() => {});
        return;
      }
      const r = el.getBoundingClientRect();
      void popouts.setDockHotzone({ left: r.left, top: r.top, width: r.width, height: r.height }).catch(() => {});
    };
    report();
    const el = toolbarRef.current;
    const ro = el ? new ResizeObserver(report) : null;
    if (el && ro) ro.observe(el);
    window.addEventListener("resize", report);
    return () => {
      ro?.disconnect();
      window.removeEventListener("resize", report);
      void popouts.setDockHotzone(null).catch(() => {});
    };
  }, [immersive, revealed]);

  // 弹出窗口拖到第二行悬停 / 松手合并
  useEffect(() => {
    const popouts = api.popouts;
    if (!popouts) return;
    const offHover = popouts.onDockHover((ev) => {
      if (!s.popoutWindows.some((w) => w.popout.label === ev.label)) return;
      setDockHover(ev.active);
    });
    const offDrop = popouts.onDockDrop((ev) => {
      const match = s.popoutWindows.find((w) => w.popout.label === ev.label);
      if (!match) return;
      s.dockDisplay(match.display);
      setDockHover(false);
      window.focus();
      s.focus();
    });
    return () => {
      offHover();
      offDrop();
      setDockHover(false);
    };
  }, [s]);

  const fullscreen = async () => {
    setMenu(null);
    await toggleFullscreen();
    s.focus();
  };

  const live = s.state === "live";

  return (
    <div className={`session-view ${immersive ? "immersive" : ""}`}>
      {immersive && <div className="hot-edge" />}
      <header ref={toolbarRef} className={`toolbar session-bar ${revealed ? "revealed" : ""}`}>
        {immersive && multi && (
          // 全屏时看不到标签栏：在这里切换到其它连接
          <div className="menu-anchor addr-switch">
            <button
              className={`addr-title switcher ${menu === "sessions" ? "on" : ""}`}
              title={t("session.switchSession")}
              onMouseDown={keepFocus}
              onClick={() => toggleMenu("sessions")}
            >
              <span className={`dot ${s.state}`} />
              <span className="host">{title}</span>
              <IconChevron size={14} />
            </button>
            {menu === "sessions" && <SessionSwitcher current={s} onClose={closeMenu} />}
          </div>
        )}
        <DisplayTabBar
          s={s}
          title={title}
          canDrag={api.kind === "desktop"}
          dockHover={dockHover}
          onFocus={() => s.focus()}
          onPopOutFailed={() => setToast(t("session.popOutFailed"))}
        />
        <SignalButton s={s} open={menu === "signal"} onToggle={() => toggleMenu("signal")} onClose={closeMenu} />
        <div className="sb-spacer" />
        <div className="tb-right">
          <StatusBadges
            s={s}
            onOpen={(sub) => {
              setSub(sub);
              setMenu("control");
            }}
          />
          <button
            className={`tb-btn icon fm-tb-btn ${s.filesDrawerOpen ? "on" : ""}`}
            title={t("cc.filesHint")}
            disabled={!live}
            onMouseDown={keepFocus}
            onClick={() => {
              const next = !s.filesDrawerOpen;
              s.setFilesDrawerOpen(next);
              if (!next) s.focus();
            }}
          >
            <IconFolder size={17} />
            {s.fm.activeTransferCount > 0 && <span className="fm-tb-badge">{s.fm.activeTransferCount}</span>}
          </button>
          <button
            className={`tb-btn icon ${immersive ? "on" : ""}`}
            title={immersive ? t("session.exitFullscreen") : t("session.fullscreen")}
            onMouseDown={keepFocus}
            onClick={fullscreen}
          >
            {immersive ? <IconShrink size={17} /> : <IconExpand size={17} />}
          </button>
          <ControlCenter
            s={s}
            open={menu === "control"}
            sub={sub}
            onSub={setSub}
            onToggle={() => {
              if (menu !== "control") setSub(null);
              toggleMenu("control");
            }}
            onClose={closeMenu}
            onToast={setToast}
            onFullscreen={fullscreen}
            immersive={immersive}
          />
        </div>
      </header>

      <div
        ref={stageRef}
        className={`stage ${dropping ? "dropping" : ""}`}
        // 拖到画面上的文件（文件夹也行）：放进对方的剪贴板，在对方那里粘贴（见 files.ts）。桌面版的窗口里拖放由 Tauri 接管
        onDragOver={(e) => {
          if (api.kind !== "web" || !live || !e.dataTransfer.types.includes("Files")) return;
          e.preventDefault();
          e.dataTransfer.dropEffect = "copy";
          if (!dropping) setDropping(true);
        }}
        onDragLeave={(e) => {
          if (e.currentTarget === e.target) setDropping(false);
        }}
        onDrop={(e) => {
          if (api.kind !== "web" || !live) return;
          e.preventDefault();
          setDropping(false);
          const files = LocalFiles.fromDataTransfer(e.dataTransfer);
          if (files && s.offerFiles(files)) setToast(t("session.filesOffered"));
        }}
      >
        <CanvasHost s={s} interactive={s.state === "live"} />
        {dropping && <div className="drop-hint">{t("session.dropFiles")}</div>}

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

        {s.notice && (
          <div className="notice" onClick={() => s.dismissNotice()}>
            <IconWarn size={16} />
            <span>{noticeText(s.notice)}</span>
          </div>
        )}
        {live && s.gamePaused && <div className="lock-hint">{t("session.clickToLock")}</div>}
        {s.remoteFiles && (
          <div className="files-bar">
            <span className="files-bar-text">
              {s.download
                ? t("session.downloading", {
                    pct: s.download.total > 0 ? Math.floor((s.download.done * 100) / s.download.total) : 0,
                  })
                : t("session.remoteFiles", {
                    n: s.remoteFiles.items.length,
                    names: s.remoteFiles.items
                      .slice(0, 3)
                      .map((i) => i.path[0])
                      .join("、")
                      .concat(s.remoteFiles.items.length > 3 ? "…" : ""),
                  })}
            </span>
            <button className="primary-btn small" disabled={s.download !== null} onClick={() => void s.downloadRemoteFiles()}>
              {t("session.download")}
            </button>
            <button className="ghost-btn small" disabled={s.download !== null} onClick={() => s.dismissRemoteFiles()}>
              ✕
            </button>
          </div>
        )}
        {toast && <div className="toast">{toast}</div>}
      </div>
      {s.filesDrawerOpen && (
        <div className="fm-overlay">
          <FileManagerView
            fm={s.fm}
            hostTitle={title}
            embedded
            onClose={() => {
              s.setFilesDrawerOpen(false);
              s.focus();
            }}
          />
        </div>
      )}
    </div>
  );
}


/** 全屏时切换到其它连接（标签栏藏起来了），仍然保持全屏 */
function SessionSwitcher({ current, onClose }: { current: RemoteSession; onClose: () => void }) {
  const sessions = useStore((st) => st.sessions);
  return (
    <Dropdown onClose={onClose} className="left session-menu">
      {sessions.map((x) => (
        <SwitcherItem
          key={x.id}
          s={x}
          active={x === current}
          onPick={() => {
            onClose();
            store.setView(x.id);
          }}
        />
      ))}
    </Dropdown>
  );
}

function SwitcherItem({ s, active, onPick }: { s: Session; active: boolean; onPick: () => void }) {
  useSession(s);
  const title = useSessionTitle(s);
  return (
    <button className={`dd-item ${active ? "active" : ""}`} onClick={onPick}>
      <span className="dd-main">
        <span className={`dot ${s.state}`} />
        <span className="ellipsis">{title}</span>
      </span>
      <span className="muted small">{s.state === "live" ? fmtCode(s.code) : sessionStateText(s)}</span>
    </button>
  );
}
