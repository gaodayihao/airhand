import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useId,
  useState,
} from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { closeTab, fmtCode, openSession, toggleFullscreen } from "../lib/actions";
import { watchLocalScreen } from "../lib/local-screen";
import { api } from "../lib/api";
import { t, useT } from "../lib/i18n";
import { LocalFiles } from "../lib/files";
import { OS } from "../lib/platform";
import { noticeText, sessionStateText } from "../lib/messages";
import type { RemoteSession } from "../lib/session";
import { store, useSession, useSessionTitle, useStore, type Session } from "../lib/store";
import { ApplicationPicker, ApplicationStatus, DetachedApplication } from "./ApplicationPanel";
import { type ControlSub, ControlCenter, StatusBadges } from "./ControlCenter";
import { DisplayTabBar } from "./DisplayTabBar";
import { FileManagerView } from "./FileManagerView";
import {
  IconAppWindow,
  IconArrowLeft,
  IconCamera,
  IconChevron,
  IconExtension,
  IconEye,
  IconFolder,
  IconPopOut,
  IconWarn,
} from "./Icons";
import { Dropdown } from "./Popover";
import { SessionOverlay } from "./SessionOverlay";
import { FullscreenControls, SessionToolbar } from "./SessionToolbar";
import { SignalButton } from "./SignalPopover";
import { AnnotationPanel, AnnotationToggle } from "./Annotation";

/** 把会话的 canvas 挂到当前位置（同一时刻只会挂在一个地方） */
export function CanvasHost({ s, interactive }: { s: RemoteSession; interactive: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  const scrollStyle = useStore((st) => st.scrollStyle);
  useLayoutEffect(() => {
    const el = ref.current!;
    s.attach(el);
    s.setInteractive(interactive);
    s.screen.tabIndex = interactive ? 0 : -1;
    if (interactive) s.focus();
    return () => {
      s.setInteractive(false);
      s.detach();
    };
  }, [s, interactive]);
  const native = interactive && s.scaleMode === "native";
  // 自动滚动、边缘滚动时不显示滚动条（见 scroll-style.ts）
  return <div ref={ref} className={`canvas-host ${native ? "native" : ""} ${native && !s.annotating && s.zoom === 1 && scrollStyle !== "bar" ? "auto-scroll" : ""}`} />;
}

/** 控制中心、信号详情、全屏时的会话切换器：同一时刻只开一个 */
type Menu = null | "signal" | "control" | "sessions" | "camera";

/** 第二行的按钮不抓走键盘焦点（同 TitleBar 的 keepFocus），否则远程画面失焦后键盘输入就断了 */
const keepFocus = (e: { preventDefault(): void }) => e.preventDefault();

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
  const wasAnnotating = useRef(false);
  useEffect(() => {
    const privacyActive = s.privacyState === "on" || s.privacyState === "starting";
    // 被控端锁屏或无法显示标注：提示接下来的点击会恢复为操作。
    if (wasAnnotating.current && !s.annotationGeneration && s.state === "live" && !s.viewOnly && !privacyActive) {
      setToast(t("annotation.unavailable"));
    }
    wasAnnotating.current = s.annotating;
  }, [s, s.annotating, s.annotationGeneration, s.privacyState]);
  /** 正在往画面上拖文件 */
  const [dropping, setDropping] = useState(false);
  const toolbarRef = useRef<HTMLElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const [revealed, setRevealed] = useState(immersive);
  // 菜单关掉后键盘回到远程画面（例如按 Esc 关掉画质面板后接着打字）
  const closeMenu = useCallback(() => {
    setMenu(null);
    s.focus();
  }, [s]);
  const toggleMenu = (m: Menu) => setMenu((cur) => (cur === m ? null : m));

  const followScreen = s.extension?.follow && s.extensionRotatable && s.extensionState === "on" && s.state === "live" && s.sid !== null;
  useEffect(() => {
    if (followScreen) return watchLocalScreen(({ width, height }) => {
      if (s.extension?.follow && width !== height) s.orientExtension(width > height);
    });
  }, [s, followScreen, s.extension?.width]);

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
    if (s.viewOnly) {
      setMenu(null);
      setDropping(false);
    }
  }, [s.viewOnly]);

  useEffect(() => {
    if (api.kind !== "desktop" || s.state !== "live" || s.filesDrawerOpen || s.viewOnly) return;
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
  }, [s, s.state, s.filesDrawerOpen, s.viewOnly]);

  useEffect(() => {
    return api.keyboardHook?.onSuspended(({ suspended }) => {
      setToast(t(suspended ? "session.hookSuspended" : "session.hookResumed"));
    });
  }, []);

  // 第一次锁定鼠标时（自动模式里被控端隐藏光标、进入游戏模式）提示怎么放开：
  // 全屏时 Esc 发给了对方，指针也碰不到屏幕边缘叫出工具栏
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
  const canSendCamera = !s.viewOnly && s.cameraState !== null && s.cameraState !== "unsupported";
  const canOutputScreen = api.kind === "desktop" && OS !== "mac" && !s.application;
  const videoOn = s.cameraEnabled || s.screenEnabled;
  const videoProblem = s.cameraError || [s.cameraState, s.screenState].some(
    (state) => state && !["available", "ready", "streaming"].includes(state));
  const videoLabel = t(s.cameraEnabled ? "camera.sharing" : s.screenEnabled ? "camera.outputOn" : "camera.title");
  const detachedApp = s.application && s.isPopped(0);
  useEffect(() => {
    if (s.appPopupBlocked) setToast(t("apps.blocked"));
  }, [s.appPopupBlocked]);

  return (
    <div className={`session-view ${immersive ? "immersive" : ""}`}>
      <SessionToolbar fullscreen={immersive} className="session-bar" headerRef={toolbarRef} onRevealChange={setRevealed}>
        {immersive && multi && (
          // 全屏时看不到标签栏：在这里切换到其它连接
          <div className="menu-anchor addr-switch">
            <button
              className={`addr-title switcher ${menu === "sessions" ? "on" : ""}`}
              title={t("session.switchSession")}
              aria-expanded={menu === "sessions"}
              onMouseDown={keepFocus}
              onClick={() => toggleMenu("sessions")}
            >
              <span className={`dot ${s.state}`} />
              <span className="host" title={title}>{title}</span>
              <IconChevron size={14} />
            </button>
            {menu === "sessions" && <SessionSwitcher current={s} onClose={closeMenu} />}
          </div>
        )}
        {s.application ? (
          <div className="display-tab active">{s.appWindow?.title ?? t("connect.application")}</div>
        ) : s.extension ? (
          <div className="display-tab active">{t("connect.extension")} · {s.extension.width}×{s.extension.height}</div>
        ) : (
          <DisplayTabBar
            s={s}
            title={title}
            canDrag={api.kind === "desktop"}
            dockHover={dockHover}
            onFocus={() => s.focus()}
            onPopOutFailed={() => setToast(t("session.popOutFailed"))}
          />
        )}
        <SignalButton s={s} open={menu === "signal"} onToggle={() => toggleMenu("signal")} onClose={closeMenu} />
        <div className="sb-spacer" />
        <div className="tb-right">
          {live && s.viewOnlyLocked === false ? (
            <button
              type="button"
              className={`tb-btn ${s.viewOnly ? "" : "icon"}`}
              aria-pressed={s.viewOnly}
              aria-label={t("connect.viewOnly")}
              disabled={s.viewOnlyPending}
              title={t(s.viewOnly ? "session.resumeControl" : "session.watchOnly")}
              onMouseDown={keepFocus}
              onClick={() => { s.setViewOnly(!s.viewOnly); closeMenu(); }}
            >
              <IconEye size={18} />
              {s.viewOnly && <span>{t("connect.viewOnly")}</span>}
            </button>
          ) : s.viewOnly && (
            <span
              className="badge"
              role="status"
              title={t(s.hostPlatform === "ios" ? "notice.iosViewOnly" : "connect.viewOnlyTip")}
            >
              <IconEye size={16} />
              {t(s.viewOnlyLocked ? "session.watchLocked" : "connect.viewOnly")}
            </span>
          )}
          {s.extension && (
            <span className="badge" title={t("extension.on")}>
              <IconExtension size={16} />
              {t("connect.extension")} · {s.extension.width}×{s.extension.height}
            </span>
          )}
          {live && s.mode === "desktop" && s.hostPlatform === "windows" && (
            <button
              className="tb-btn icon"
              title={t("apps.alongside")}
              aria-label={t("apps.alongside")}
              onMouseDown={keepFocus}
              onClick={() => void openSession(s.code, s.settings, { mode: "application" })}
            >
              <IconAppWindow size={18} />
            </button>
          )}
          {live && s.appWindow && (
            <>
              <button
                className="tb-btn"
                title={t("apps.switch")}
                aria-label={t("apps.switch")}
                onMouseDown={keepFocus}
                onClick={() => s.listApplications()}
              >
                <IconArrowLeft size={17} />
                <span>{t("apps.switch")}</span>
              </button>
              {!detachedApp && (
                <button
                  className="tb-btn icon"
                  title={t("session.popOut")}
                  aria-label={t("session.popOut")}
                  onMouseDown={keepFocus}
                  onClick={() => {
                    if (!s.popOut(0)) setToast(t("apps.blocked"));
                  }}
                >
                  <IconPopOut size={17} />
                </button>
              )}
            </>
          )}
          <StatusBadges
            s={s}
            onOpen={(sub) => {
              setSub(sub);
              setMenu("control");
            }}
          />
          <AnnotationToggle s={s} screen={s.screen} />
          {live && (canSendCamera || canOutputScreen) && (
            <div className="menu-anchor">
              <button type="button" className={`tb-btn icon ${videoOn ? "on" : ""}`}
                aria-expanded={menu === "camera"} aria-label={videoLabel} title={videoLabel}
                onMouseDown={keepFocus}
                onClick={() => toggleMenu("camera")}>
                <IconCamera size={17} />
                {videoProblem ? <span className="tb-dot warn" /> : videoOn && <span className="tb-dot" />}
              </button>
              {menu === "camera" && (
                <Dropdown onClose={closeMenu} className="audio-menu">
                  {canSendCamera && <CameraSwitch s={s} output={false} />}
                  {canOutputScreen && <CameraSwitch s={s} output />}
                </Dropdown>
              )}
            </div>
          )}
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
          <FullscreenControls fullscreen={immersive} target={s} onToggle={fullscreen} />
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
      </SessionToolbar>

      <div
        ref={stageRef}
        className={`stage ${dropping ? "dropping" : ""}`}
        // 拖到画面上的文件（文件夹也行）：放进对方的剪贴板，在对方那里粘贴（见 files.ts）。桌面版的窗口里拖放由 Tauri 接管
        onDragOver={(e) => {
          if (api.kind !== "web" || !live || !e.dataTransfer.types.includes("Files")) return;
          e.preventDefault();
          if (!s.clipboardSync) {
            e.dataTransfer.dropEffect = "none";
            return;
          }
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
          if (!s.clipboardSync) return;
          const files = LocalFiles.fromDataTransfer(e.dataTransfer);
          if (files && s.offerFiles(files)) setToast(t("session.filesOffered"));
        }}
      >
        {live && s.extension && s.extensionState !== "on" ? <ExtensionStatus s={s} />
          : !s.application ? <CanvasHost s={s} interactive={live} /> : live && (
          !s.appWindow ? <ApplicationPicker s={s} /> : detachedApp ? <DetachedApplication s={s} /> : (
            <>
              <CanvasHost s={s} interactive={s.appInteractive} />
              <ApplicationStatus s={s} />
            </>
          )
        )}
        {live && s.annotating && <AnnotationPanel s={s} screen={s.screen} />}
        {dropping && <div className="drop-hint">{t("session.dropFiles")}</div>}

        {!live && <SessionOverlay key={s.state} s={s} />}

        {s.notice && (
          <button className="notice" onClick={() => { s.dismissNotice(); s.focus(); }}>
            <IconWarn size={16} />
            <span>{noticeText(s.notice, s.hostPlatform)}</span>
          </button>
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
        {toast && <div className="toast" role="status">{toast}</div>}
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

function CameraSwitch({ s, output }: { s: RemoteSession; output: boolean }) {
  const id = useId();
  const state = output ? s.screenState : s.cameraState;
  const on = output ? s.screenEnabled : s.cameraEnabled;
  const hint = () => {
    if (!output && s.cameraError) return t(`camera.local.${s.cameraError}` as const);
    switch (state) {
      case "ready": return t(output ? "camera.screenReady" : "camera.ready");
      case "streaming": return t(output ? "camera.screenLive" : "camera.live");
      case "noDriver": return t(output ? "camera.driverHere" : "camera.driverThere");
      case "noPermission": return t(output ? "camera.permissionHere" : "camera.permissionThere");
      case "busy": return t("camera.busy");
      case "failed": return t("camera.failed");
      default: return t(on ? "camera.starting" : output ? "camera.screenHint" : "camera.hint");
    }
  };
  return (
    <label className="dd-item toggle" htmlFor={id}>
      <span>
        <span id={`${id}-label`}>{t(output ? "camera.screen" : "camera.send")}</span>
        <span id={`${id}-hint`} className="muted small block" aria-live="polite">{hint()}</span>
      </span>
      <input id={id} type="checkbox" className="switch" checked={on}
        aria-labelledby={`${id}-label`} aria-describedby={`${id}-hint`}
        onChange={(e) => output ? s.setScreenEnabled(e.target.checked) : s.setCameraEnabled(e.target.checked)} />
    </label>
  );
}

function ExtensionStatus({ s }: { s: RemoteSession }) {
  const state = s.extensionState;
  const waiting = state === null || state === "starting";
  const hint = waiting ? t("extension.starting") : state === "unavailable" ? t("problem.extensionUnavailable")
    : state === "privacy" ? t("extension.privacy") : t("extension.failed");
  return (
    <div className="stage-overlay">
      <div className="overlay-card" role="status">
        {waiting ? <span className="spinner" /> : <IconWarn size={22} />}
        <p>{hint}</p>
        <button className="ghost-btn" onClick={() => closeTab(s.id)}>{t("common.disconnect")}</button>
      </div>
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
        {s.kind === "desktop" && s.viewOnly && <span className="badge">{t("connect.viewOnly")}</span>}
        {s.kind === "desktop" && s.extension && <span className="badge">{t("connect.extension")}</span>}
      </span>
      <span className="muted small">{s.state === "live" ? fmtCode(s.code) : sessionStateText(s)}</span>
    </button>
  );
}
