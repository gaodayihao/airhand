// 弹出窗口里的界面（对方的一个显示器放在单独的窗口里，见 lib/popout.ts）：主窗口的 React 用 portal 渲染进那个窗口，
// 事件、状态都和主窗口共用。显示器弹窗使用无边框自定义顶栏；桌面版远程应用只显示应用本身。
import { useCallback, useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { api } from "../lib/api";
import { t, useT } from "../lib/i18n";
import { sessionStateText } from "../lib/messages";
import { NATIVE_WINDOW_BUTTONS } from "../lib/platform";
import type { Popout } from "../lib/popout";
import type { RemoteSession } from "../lib/session";
import { isDesktop, useSession, useSessionTitle, useStore } from "../lib/store";
import { displayTabText } from "./DisplayTabBar";
import {
  IconPopIn,
  IconWarn,
  IconWinClose,
  IconWinMaximize,
  IconWinMinimize,
  IconWinRestore,
} from "./Icons";
import { FullscreenControls, SessionToolbar } from "./SessionToolbar";
import { SignalButton } from "./SignalPopover";
import { ApplicationStatus } from "./ApplicationPanel";
import { AnnotationPanel, AnnotationToggle } from "./Annotation";

const keepFocus = (e: { preventDefault(): void }) => e.preventDefault();

/** 所有会话的弹出窗口里的界面 */
export function Popouts() {
  const sessions = useStore((st) => st.sessions);
  return (
    <>
      {sessions.filter(isDesktop).map((s) => (
        <SessionPopouts key={s.id} s={s} />
      ))}
    </>
  );
}

function SessionPopouts({ s }: { s: RemoteSession }) {
  useSession(s);
  return (
    <>
      {s.popoutWindows.map(({ display, popout, gamePaused }) =>
        createPortal(
          <PopoutView s={s} p={popout} display={display} gamePaused={gamePaused} />,
          popout.ui,
          popout.label,
        ),
      )}
    </>
  );
}

function PopoutView({ s, p, display, gamePaused }: { s: RemoteSession; p: Popout; display: number; gamePaused: boolean }) {
  // 订阅语言切换（文案直接用导入的 t）
  useT();
  const host = useSessionTitle(s);
  const seamless = s.application && api.kind === "desktop";
  const info = s.displays.find((d) => d.index === display);
  const tabLabel = info ? displayTabText(info) : t("session.display", { n: display + 1 });
  const title = s.appWindow
    ? `${s.appWindow.title} · ${host}${seamless ? "" : " — Airhand"}`
    : `${host} · ${tabLabel}${s.viewOnly ? ` · ${t("connect.viewOnly")}` : ""}`;
  // 窗口标题（桌面版由 Rust 同步到系统标题栏）
  useEffect(() => p.setTitle(title), [p, title]);
  const fullscreen = p.fullscreen;
  const [signalOpen, setSignalOpen] = useState(false);
  const closeSignal = useCallback(() => {
    setSignalOpen(false);
    p.screen.focus({ preventScroll: true });
  }, [p]);
  const live = s.state === "live";

  const startDrag = (e: { button: number; preventDefault(): void }) => {
    e.preventDefault();
    if (e.button === 0 && !fullscreen && api.popouts) p.startDragging();
  };

  return (
    <>
      {!seamless && (
        <SessionToolbar
          fullscreen={fullscreen}
          popout
          application={s.application}
          className={NATIVE_WINDOW_BUTTONS && !fullscreen ? "native-buttons" : undefined}
        >
          <div
            className="display-tab active popout-tab"
            title={s.appWindow ? title : info?.primary ? t("tab.primaryTip", { w: info.width, h: info.height }) : info ? `${info.width}×${info.height}` : tabLabel}
            onMouseDown={startDrag}
          >
            {s.appWindow ? s.appWindow.title : tabLabel}
          </div>
          <SignalButton
            s={s}
            open={signalOpen}
            onToggle={() => setSignalOpen((v) => !v)}
            onClose={closeSignal}
            win={p.win}
          />
          <div
            className="popout-drag"
            onMouseDown={startDrag}
            onDoubleClick={() => {
              if (!fullscreen && api.popouts) p.toggleMaximize();
            }}
          />
          <div className="popout-actions">
            <AnnotationToggle s={s} screen={p.screen} />
            <button
              className="tb-btn icon"
              title={t("session.popIn")}
              aria-label={t("session.popIn")}
              onMouseDown={keepFocus}
              onClick={() => {
                s.dockDisplay(display);
                window.focus();
                s.focus();
              }}
            >
              <IconPopIn size={17} />
            </button>
            <FullscreenControls fullscreen={fullscreen} target={p} onToggle={() => void p.setFullscreen(!fullscreen, !s.viewOnly)} />
            {api.popouts && !NATIVE_WINDOW_BUTTONS && !fullscreen && (
              <div className="win-buttons">
                <button
                  className="win-btn"
                  title={t("window.minimize")}
                  onMouseDown={keepFocus}
                  onClick={() => p.minimize()}
                >
                  <IconWinMinimize />
                </button>
                <button
                  className="win-btn"
                  title={p.maximized ? t("window.restore") : t("window.maximize")}
                  onMouseDown={keepFocus}
                  onClick={() => p.toggleMaximize()}
                >
                  {p.maximized ? <IconWinRestore /> : <IconWinMaximize />}
                </button>
                <button
                  className="win-btn close"
                  title={t("window.close")}
                  onMouseDown={keepFocus}
                  onClick={() => p.close()}
                >
                  <IconWinClose />
                </button>
              </div>
            )}
          </div>
        </SessionToolbar>
      )}
      {!live && (
        <div className="stage-overlay">
          <div className="overlay-card">
            {s.state === "closed" ? <IconWarn size={28} /> : <span className="spinner large" />}
            <div className="overlay-title">{sessionStateText(s)}</div>
            {s.state === "closed" && <div className="muted small">{t("session.popoutClosedHint")}</div>}
          </div>
        </div>
      )}
      {live && s.application && (!seamless || !s.appReady || s.appState === "minimized") && <ApplicationStatus s={s} />}
      {live && s.annotating && <AnnotationPanel s={s} screen={p.screen} />}
      {live && !s.annotating && gamePaused && <div className="lock-hint">{t("session.clickToLock")}</div>}
    </>
  );
}
