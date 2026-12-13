// 弹出窗口里的界面（对方的一个显示器放在单独的窗口里，见 lib/popout.ts）：主窗口的 React 用 portal 渲染进那个窗口，
// 事件、状态都和主窗口共用。无边框自定义顶栏（与主窗口第二行一致）：显示器标签（可按住拖回主窗口合并）、
// 信号图标与时长（可点击弹出详情卡）、放回主窗口、全屏、以及窗口控制按钮。
import { useCallback, useEffect, useRef, useState } from "react";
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
  IconExpand,
  IconPopIn,
  IconShrink,
  IconWarn,
  IconWinClose,
  IconWinMaximize,
  IconWinMinimize,
  IconWinRestore,
} from "./Icons";
import { useToolbarReveal } from "./SessionView";
import { SignalButton } from "./SignalPopover";
import { ApplicationStatus } from "./ApplicationPanel";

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
  const info = s.displays.find((d) => d.index === display);
  const tabLabel = info ? displayTabText(info) : t("session.display", { n: display + 1 });
  const title = s.appWindow
    ? `${s.appWindow.title} · ${host} — Airhand`
    : `${host} · ${tabLabel}${s.viewOnly ? ` · ${t("connect.viewOnly")}` : ""}`;
  // 窗口标题（桌面版由 Rust 同步到系统标题栏）
  useEffect(() => p.setTitle(title), [p, title]);
  const fullscreen = p.fullscreen;
  const bar = useRef<HTMLElement>(null);
  const floating = fullscreen || s.application;
  const revealed = useToolbarReveal(floating, bar, p.win);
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
      {floating && <div className="hot-edge" />}
      <header
        ref={bar}
        className={`popout-bar ${revealed ? "revealed" : ""} ${NATIVE_WINDOW_BUTTONS && !fullscreen ? "native-buttons" : ""}`}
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
          <button
            className="tb-btn icon"
            title={t("session.popIn")}
            onMouseDown={keepFocus}
            onClick={() => {
              s.dockDisplay(display);
              window.focus();
              s.focus();
            }}
          >
            <IconPopIn size={17} />
          </button>
          <button
            className={`tb-btn icon ${fullscreen ? "on" : ""}`}
            title={fullscreen ? t("session.exitFullscreen") : t("session.fullscreen")}
            onMouseDown={keepFocus}
            // 在这个窗口里的点击里进入全屏：浏览器只在用户操作里让网页全屏
            onClick={() => void p.setFullscreen(!fullscreen, !s.viewOnly)}
          >
            {fullscreen ? <IconShrink size={17} /> : <IconExpand size={17} />}
          </button>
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
      </header>
      {!live && (
        <div className="stage-overlay">
          <div className="overlay-card">
            {s.state === "closed" ? <IconWarn size={28} /> : <span className="spinner large" />}
            <div className="overlay-title">{sessionStateText(s)}</div>
            {s.state === "closed" && <div className="muted small">{t("session.popoutClosedHint")}</div>}
          </div>
        </div>
      )}
      {live && s.application && <ApplicationStatus s={s} />}
      {live && gamePaused && <div className="lock-hint">{t("session.clickToLock")}</div>}
    </>
  );
}
