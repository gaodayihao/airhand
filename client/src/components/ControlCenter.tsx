// 右上角的"控制中心"：把原来工具栏上的画质、快捷键、剪贴板、声音、麦克风、安全、手柄、鼠标、缩放、
// 显示器、全屏、断开都收进一个菜单。一级菜单项悬停（约 120ms 的 hover-intent）或点击时，在一级菜单的
// 左侧展开二级面板。零功能丢失：每个原按钮的功能、提示、禁用条件都在这里。
import {
  type ReactNode,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { closeTab } from "../lib/actions";
import { api, MOUSE_MODES, type MouseMode, type Platform } from "../lib/api";
import { ORIENTATIONS } from "../lib/connection-form";
import { type MsgKey, t, useT } from "../lib/i18n";
import { gamepads } from "../lib/gamepad";
import { errorText, gamepadHint } from "../lib/messages";
import { OS } from "../lib/platform";
import { SCROLL_STYLES } from "../lib/scroll-style";
import { SCALE_MODES, ZOOM_LEVELS, type RemoteSession, type ScaleMode } from "../lib/session";
import { store, useStore } from "../lib/store";
import { displayTabText } from "./DisplayTabBar";
import {
  IconChevron,
  IconControl,
  IconController,
  IconExpand,
  IconFit,
  IconFolder,
  IconGamepad,
  IconKeyboard,
  IconMic,
  IconMicOff,
  IconMonitor,
  IconMouse,
  IconPointer,
  IconPopIn,
  IconPopOut,
  IconPower,
  IconShield,
  IconShieldOff,
  IconShrink,
  IconSliders,
  IconVolume,
  IconVolumeOff,
} from "./Icons";
import { Popover } from "./Popover";
import { QualityPanel } from "./QualityPanel";
import { SecurityPanel } from "./SecurityPanel";
import { VirtualDisplayPanel } from "./VirtualDisplayPanel";
import { ExtensionPositionPicker } from "./ExtensionPositionPicker";

export type ControlSub = "displays" | "virtualDisplay" | "quality" | "window" | "sound" | "peripherals" | "tools" | "security";

type Combo = { label: MsgKey; keys: string[] };

const WINDOWS_COMBOS: Combo[] = [
  { label: "combo.ctrlAltDel", keys: ["ControlLeft", "AltLeft", "Delete"] },
  { label: "combo.winStart", keys: ["MetaLeft"] },
  { label: "combo.altTab", keys: ["AltLeft", "Tab"] },
  { label: "combo.winD", keys: ["MetaLeft", "KeyD"] },
  { label: "combo.winE", keys: ["MetaLeft", "KeyE"] },
  { label: "combo.winR", keys: ["MetaLeft", "KeyR"] },
  { label: "combo.taskManager", keys: ["ControlLeft", "ShiftLeft", "Escape"] },
  { label: "combo.altF4", keys: ["AltLeft", "F4"] },
  { label: "combo.printScreen", keys: ["PrintScreen"] },
];

// Linux 桌面（GNOME / KDE 等）的常用快捷键
const LINUX_COMBOS: Combo[] = [
  { label: "combo.super", keys: ["MetaLeft"] },
  { label: "combo.altTab", keys: ["AltLeft", "Tab"] },
  { label: "combo.superD", keys: ["MetaLeft", "KeyD"] },
  { label: "combo.terminal", keys: ["ControlLeft", "AltLeft", "KeyT"] },
  { label: "combo.altF2", keys: ["AltLeft", "F2"] },
  { label: "combo.superL", keys: ["MetaLeft", "KeyL"] },
  { label: "combo.altF4", keys: ["AltLeft", "F4"] },
  { label: "combo.printScreen", keys: ["PrintScreen"] },
];

// macOS 的常用快捷键（Command 键在对方那边就是 MetaLeft）
const MAC_COMBOS: Combo[] = [
  { label: "combo.cmdTab", keys: ["MetaLeft", "Tab"] },
  { label: "combo.spotlight", keys: ["MetaLeft", "Space"] },
  { label: "combo.missionControl", keys: ["ControlLeft", "ArrowUp"] },
  { label: "combo.forceQuit", keys: ["MetaLeft", "AltLeft", "Escape"] },
  { label: "combo.cmdQ", keys: ["MetaLeft", "KeyQ"] },
  { label: "combo.lockMac", keys: ["ControlLeft", "MetaLeft", "KeyQ"] },
  { label: "combo.screenshotMac", keys: ["MetaLeft", "ShiftLeft", "Digit5"] },
];

/** 被控端平台对应的快捷键。hello 之前不知道平台，按系统名称猜（Windows 报告 "Windows 11 ..."，macOS 报告 "macOS 15.3"） */
const combosFor = (platform: Platform | null, os: string) => {
  if (platform === "mac") return MAC_COMBOS;
  if (platform === "linux") return LINUX_COMBOS;
  if (platform === "windows") return WINDOWS_COMBOS;
  return os === "" || /windows/i.test(os) ? WINDOWS_COMBOS : /^macos/i.test(os) ? MAC_COMBOS : LINUX_COMBOS;
};

/** 鼠标模式的图标 */
const MOUSE_ICONS: Record<MouseMode, typeof IconMouse> = { auto: IconMouse, desktop: IconPointer, game: IconGamepad };

/** hover-intent：鼠标停在一级菜单项上这么久才展开它的二级面板（斜着移向左侧的二级面板时不会误切换） */
const HOVER_INTENT_MS = 120;

export function audioHint(s: RemoteSession): string {
  if (!s.audioEnabled) return t("audio.muted");
  if (s.audioError !== null) return t("notice.audioFailed", { detail: s.audioError });
  const st = s.audio.stats;
  return st ? t("audio.jitter", { ms: Math.round(st.targetMs) }) : t("audio.remote");
}

/** 麦克风打开了、但声音没发过去（本机采集不了，或者对方现在接不了） */
export function micProblem(s: RemoteSession): boolean {
  return s.micError !== null || (s.micEnabled && s.micState !== "ready");
}

function micHint(s: RemoteSession): string {
  if (s.micError !== null) return t(`mic.local.${s.micError}` as const);
  const device = "Airhand Microphone";
  switch (s.micState) {
    case "noDriver":
      return t("mic.noDriver");
    case "preparing":
      return t("mic.preparing");
    // 旧版本的 Windows 被控端（用 Steam Streaming Microphone）才会说的
    case "noDevice":
      return t("mic.noDevice");
    case "steamMissing":
      return t("mic.steamMissing");
    case "setupFailed":
      return t("mic.setupFailed", { detail: s.micDetail ?? "—" });
    case "busy":
      return t("mic.busy");
    case "failed":
      return t("mic.failed", { device, detail: s.micDetail ?? "—" });
    default: {
      const hint = t(s.micLive ? "mic.live" : "mic.ready", { device });
      return s.hostPlatform === "mac" ? `${hint} ${t("mic.macPermission")}` : hint;
    }
  }
}

/** 防窥模式开着或者正在打开 */
export function privacyActive(s: RemoteSession): boolean {
  return s.privacyState === "on" || s.privacyState === "starting";
}

function syncHint(s: RemoteSession): string {
  if (!s.audioEnabled) return t("sync.needSound");
  const { skewMs, videoDelayMs, extraMs } = s.syncStats;
  if (skewMs === null) return t("sync.waiting");
  const skew = Math.round(skewMs);
  if (!s.avSync) return skew >= 0 ? t("sync.audioLate", { ms: skew }) : t("sync.videoLate", { ms: -skew });
  const before = skew >= 0 ? t("sync.wasAudioLate", { ms: skew }) : t("sync.wasVideoLate", { ms: -skew });
  if (extraMs > 0) return t("sync.audioDelayed", { ms: Math.round(extraMs), before });
  return t("sync.videoDelayed", { ms: Math.round(videoDelayMs), before });
}

/** 工具栏右侧的紧凑状态徽章：只在防窥生效 / 失败、麦克风开着 / 出问题、声音异常、手柄转发开着时才出现 */
export function StatusBadges({ s, onOpen }: { s: RemoteSession; onOpen: (sub: ControlSub) => void }) {
  useT();
  useSyncExternalStore(gamepads.subscribe, gamepads.getVersion);
  const badges: { key: string; sub: ControlSub; warn: boolean; title: string; icon: ReactNode }[] = [];
  if (privacyActive(s) || s.privacyState === "failed") {
    const failed = s.privacyState === "failed";
    badges.push({
      key: "privacy",
      sub: "security",
      warn: failed,
      title: t(failed ? "cc.badge.privacyFailed" : "cc.badge.privacy"),
      icon: <IconShield size={15} />,
    });
  }
  if (s.micLive || micProblem(s)) {
    badges.push({
      key: "mic",
      sub: "sound",
      warn: micProblem(s),
      title: s.micLive ? t("session.micOn") : t("cc.badge.mic"),
      icon: s.micEnabled ? <IconMic size={15} /> : <IconMicOff size={15} />,
    });
  }
  if (s.audioEnabled && s.audioError !== null) {
    badges.push({ key: "audio", sub: "sound", warn: true, title: t("cc.badge.audio"), icon: <IconVolumeOff size={15} /> });
  }
  if (s.gamepadState !== null && gamepads.pads.length > 0 && s.gamepadEnabled) {
    badges.push({
      key: "gamepad",
      sub: "peripherals",
      warn: s.gamepadState !== "ready",
      title: s.gamepadSendable ? t("session.gamepadOn") : t("cc.badge.gamepad"),
      icon: <IconController size={15} />,
    });
  }
  if (badges.length === 0) return null;
  return (
    <div className="status-badges">
      {badges.map((b) => (
        <button
          key={b.key}
          className={`status-badge ${b.warn ? "warn" : ""}`}
          title={b.title}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => onOpen(b.sub)}
        >
          {b.icon}
        </button>
      ))}
    </div>
  );
}

export function ControlCenter({
  s,
  open,
  sub,
  onSub,
  onToggle,
  onClose,
  onToast,
  onFullscreen,
  immersive,
  win,
}: {
  s: RemoteSession;
  open: boolean;
  sub: ControlSub | null;
  onSub: (sub: ControlSub | null) => void;
  onToggle: () => void;
  onClose: () => void;
  onToast: (text: string) => void;
  onFullscreen: () => void;
  immersive: boolean;
  win?: Window;
}) {
  useT();
  useSyncExternalStore(gamepads.subscribe, gamepads.getVersion);
  const pads = gamepads.pads;
  const mobileHost = s.hostPlatform === "android" || s.hostPlatform === "ios";
  const hasGamepad = s.gamepadState !== null && pads.length > 0;
  const rows: { key: ControlSub; icon: ReactNode; label: string; dot?: "on" | "warn" }[] = [];
  if (!s.application && ((s.extension && s.extensionState === "on" && s.extension.width !== s.extension.height) || (!s.extension && s.displays.length > 1))) {
    rows.push({
      key: "displays",
      icon: <IconMonitor size={16} />,
      label: s.extension ? t("extension.orientation") : t("cc.displays"),
    });
  }
  if (!s.application && (s.virtualDisplay || s.virtualLayout)) {
    rows.push({
      key: "virtualDisplay",
      icon: <IconMonitor size={16} />,
      label: t("virtual.title"),
    });
  }
  rows.push({ key: "quality", icon: <IconSliders size={16} />, label: t("session.quality") });
  if (!s.application || (s.appWindow && !s.isPopped(0))) {
    rows.push({
      key: "window",
      icon: <IconFit size={16} />,
      label: t("cc.window"),
      dot: s.scaleMode !== "fit" ? "on" : undefined,
    });
  }
  if (!s.application) {
    rows.push({
      key: "sound",
      icon: s.audioEnabled ? <IconVolume size={16} /> : <IconVolumeOff size={16} />,
      label: t("cc.sound"),
      dot: s.audioEnabled && s.audioError !== null ? "warn" : undefined,
    });
  }
  if (!s.viewOnly && (!mobileHost || hasGamepad)) {
    rows.push({
      key: "peripherals",
      icon: <IconMouse size={16} />,
      label: t("cc.peripherals"),
      dot: s.mouseMode === "game" ? "on" : undefined,
    });
  }
  if (!s.viewOnly) {
    rows.push({ key: "tools", icon: <IconKeyboard size={16} />, label: t("cc.tools"), dot: s.clipboardSync ? "on" : undefined });
    if (!s.extension) {
      rows.push({
        key: "security",
        icon: privacyActive(s) ? <IconShield size={16} /> : <IconShieldOff size={16} />,
        label: t("cc.security"),
        dot: s.privacyState === "failed" ? "warn" : s.privacyState === "on" || s.hostMuted ? "on" : undefined,
      });
    }
  }

  // 展开项被隐藏（例如显示器只剩一个了）：回到不展开
  const current = sub && rows.some((r) => r.key === sub) ? sub : null;

  const hover = useRef<number | undefined>(undefined);
  useEffect(() => () => clearTimeout(hover.current), []);
  const intent = (key: ControlSub) => {
    clearTimeout(hover.current);
    if (key === current) return;
    hover.current = window.setTimeout(() => onSub(key), HOVER_INTENT_MS);
  };

  // 二级面板在窄窗口里会超出窗口左边：这时改为盖在一级菜单上（左边留 8px）
  const slot = useRef<HTMLDivElement>(null);
  const [overlap, setOverlap] = useState(false);
  useLayoutEffect(() => {
    setOverlap(false);
  }, [current]);
  useLayoutEffect(() => {
    const el = slot.current;
    if (!el || overlap) return;
    const rect = el.getBoundingClientRect();
    const viewW = (win ?? window).innerWidth;
    if (rect.left < 8 || rect.right > viewW - 8) setOverlap(true);
  });

  return (
    <div className="menu-anchor">
      <button
        className={`tb-btn control-btn ${open ? "on" : ""}`}
        title={t("cc.title")}
        onMouseDown={(e) => e.preventDefault()}
        onClick={onToggle}
      >
        <IconControl size={16} />
        <span>{t("cc.title")}</span>
        {(privacyActive(s) || s.micLive) && <span className="tb-dot" />}
      </button>
      {open && (
        <Popover className="control-center" onClose={onClose} win={win}>
          {rows.map((r) => (
            <button
              key={r.key}
              className={`dd-item cc-item ${current === r.key ? "active" : ""}`}
              onMouseDown={(e) => e.preventDefault()}
              onMouseEnter={() => intent(r.key)}
              onMouseLeave={() => clearTimeout(hover.current)}
              onClick={() => {
                clearTimeout(hover.current);
                onSub(current === r.key ? null : r.key);
              }}
            >
              <span className="dd-main">
                {r.icon}
                <span>{r.label}</span>
                {r.dot && <span className={`cc-dot ${r.dot}`} />}
              </span>
              <IconChevron size={14} />
            </button>
          ))}
          <div className="dd-sep" />
          <button
            className="dd-item cc-item"
            disabled={s.state !== "live"}
            onMouseDown={(e) => e.preventDefault()}
            onMouseEnter={() => onSub(null)}
            onClick={() => {
              onClose();
              s.setFilesDrawerOpen(true);
            }}
          >
            <span className="dd-main">
              <IconFolder size={16} />
              <span>{t("cc.files")}</span>
              {s.fm.activeTransferCount > 0 && <span className="cc-dot on" />}
            </span>
          </button>
          <button
            className="dd-item cc-item"
            onMouseDown={(e) => e.preventDefault()}
            onMouseEnter={() => onSub(null)}
            onClick={onFullscreen}
          >
            <span className="dd-main">
              {immersive ? <IconShrink size={16} /> : <IconExpand size={16} />}
              <span>{immersive ? t("session.exitFullscreen") : t("session.fullscreen")}</span>
            </span>
          </button>
          <button
            className="dd-item cc-item danger"
            onMouseDown={(e) => e.preventDefault()}
            onMouseEnter={() => onSub(null)}
            onClick={() => closeTab(s.id)}
          >
            <span className="dd-main">
              <IconPower size={16} />
              <span>{s.state === "live" ? t("cc.exit") : t("session.disconnect")}</span>
            </span>
          </button>
          {current && (
            <div ref={slot} className={`cc-sub ${overlap ? "overlap" : ""} sub-${current}`}>
              <SubPanel sub={current} s={s} onClose={onClose} onToast={onToast} />
            </div>
          )}
        </Popover>
      )}
    </div>
  );
}

function SubPanel({
  sub,
  s,
  onClose,
  onToast,
}: {
  sub: ControlSub;
  s: RemoteSession;
  onClose: () => void;
  onToast: (text: string) => void;
}) {
  switch (sub) {
    case "displays":
      return <DisplaysPanel s={s} onClose={onClose} onToast={onToast} />;
    case "virtualDisplay":
      return (s.virtualDisplay || s.virtualLayout)
        ? <VirtualDisplayPanel s={s} key={JSON.stringify([s.virtualDisplay?.settings, s.virtualLayout?.monitors])} />
        : null;
    case "quality":
      return <QualityPanel s={s} onClose={onClose} embedded />;
    case "window":
      return <WindowPanel s={s} onClose={onClose} />;
    case "sound":
      return <SoundPanel s={s} />;
    case "peripherals":
      return <PeripheralsPanel s={s} onClose={onClose} />;
    case "tools":
      return <ToolsPanel s={s} onClose={onClose} onToast={onToast} />;
    case "security":
      return <SecurityPanel s={s} />;
  }
}

/** 显示器：点切换、放到单独窗口 / 放回来（网页版靠这里的按钮开窗口：浏览器只在点击里让开），同时查看全部屏幕 */
function DisplaysPanel({ s, onClose, onToast }: { s: RemoteSession; onClose: () => void; onToast: (text: string) => void }) {
  const showingAll = s.allDisplays && s.shown.length > 1;
  return (
    <div className="cc-list display-menu">
      {s.extension && (
        <>
          {s.extensionPositionSupported && (
            <ExtensionPositionPicker
              value={s.extension.position}
              disabled={s.state !== "live" || s.extensionState !== "on" || s.extensionShared}
              onChange={(position) => s.setExtensionPosition(position)}
            />
          )}
          {s.extensionRotatable ? ORIENTATIONS.map((mode) => (
            <button
              key={mode}
              className={`dd-item ${s.extensionOrientation === mode ? "active" : ""}`}
              aria-pressed={s.extensionOrientation === mode}
              onClick={() => {
                s.setExtensionOrientation(mode);
                onClose();
              }}
            >
              {t(`extension.${mode}`)}
            </button>
          )) : (
            <div className="dd-foot muted small">
              {t(s.extensionShared ? "extension.shared" : "extension.update")}
            </div>
          )}
          <div className="dd-foot muted small">{t("extension.on")}</div>
        </>
      )}
      {!s.extension && s.displays.length > 1 && s.displays.map((d) => {
        const popped = s.isPopped(d.index);
        const canPop = s.canPopOut(d.index);
        return (
          <div key={d.index} className="dd-row">
            <button
              className={`dd-item ${(showingAll ? s.shown.includes(d.index) : d.index === s.currentDisplay) ? "active" : ""}`}
              onClick={() => {
                // 点一个显示器：只看它；它在单独的窗口里时切到那个窗口
                if (popped) {
                  s.focusPopout(d.index);
                  return;
                }
                s.selectDisplay(d.index);
                onClose();
              }}
            >
              <span>
                {displayTabText(d)}
                {d.primary ? t("session.primary") : ""}
                {popped && <span className="muted small block">{t("session.inWindow")}</span>}
              </span>
              <span className="muted small">
                {d.width}×{d.height}
              </span>
            </button>
            {(popped || canPop) && (
              <button
                className="dd-icon"
                title={popped ? t("session.popIn") : t("session.popOut")}
                onClick={() => {
                  if (popped) {
                    s.dockDisplay(d.index);
                    onClose();
                  } else if (!s.popOut(d.index)) {
                    onToast(t("session.popOutFailed"));
                  }
                }}
              >
                {popped ? <IconPopIn size={16} /> : <IconPopOut size={16} />}
              </button>
            )}
          </div>
        );
      })}
      {!s.extension && s.canShowAll && (
        <>
          <div className="dd-sep" />
          <label className="dd-item toggle">
            <span>
              {t("session.showAll")}
              <span className="muted small block">{t("session.showAllHint")}</span>
              {s.displays.length > s.maxStreams && (
                <span className="muted small block">{t("session.showAllLimit", { n: s.maxStreams })}</span>
              )}
            </span>
            <input
              type="checkbox"
              className="switch"
              checked={s.allDisplays}
              onChange={(e) => {
                s.setAllDisplays(e.target.checked);
                s.focus();
              }}
            />
          </label>
          <div className="dd-foot muted small">{t("session.popOutHint")}</div>
        </>
      )}
    </div>
  );
}

/** 窗口：两种适应窗口、原始大小、本地缩放，以及原始大小时的滚屏方式（见 scroll-style.ts） */
function WindowPanel({ s, onClose }: { s: RemoteSession; onClose: () => void }) {
  const scrollStyle = useStore((st) => st.scrollStyle);
  // 按百分比缩放后仍超出窗口时只用滚动条，自动滚动、边缘滚动只用在 1:1。
  const fixedZoom = s.scaleMode === "native" && s.zoom !== 1;
  const option = (mode: ScaleMode, zoom = 1) => {
    const active = s.scaleMode === mode && s.zoom === zoom;
    return (
      <button
        key={`${mode}-${zoom}`}
        type="button"
        className={`dd-item ${active ? "active" : ""}`}
        aria-pressed={active}
        onClick={() => {
          s.setScaleMode(mode, zoom);
          onClose();
        }}
      >
        {zoom === 1 ? t(`scale.${mode}`) : t("scale.zoomPercent", { percent: zoom * 100 })}
      </button>
    );
  };
  return (
    <div className="cc-list scale-menu">
      {/* 扩展屏本来就不按窗口限制分辨率，两种适应窗口一样。 */}
      {SCALE_MODES.map((m) => m === "localFit" && s.extension ? null : option(m))}
      <div className="dd-sep" />
      <div className="scale-levels">
        {ZOOM_LEVELS.map((zoom) => option("native", zoom))}
      </div>
      <div className="dd-sep" />
      <div className="dd-title pop-title">{t("scale.scrollStyle")}</div>
      {SCROLL_STYLES.map((m) => (
        <button
          key={m}
          className={`dd-item ${scrollStyle === m ? "active" : ""}`}
          disabled={fixedZoom}
          title={fixedZoom ? t("scale.zoomScrollbar") : undefined}
          onClick={() => {
            store.setScrollStyle(m);
            onClose();
          }}
        >
          {t(`scroll.${m}`)}
        </button>
      ))}
    </div>
  );
}

/** 声音：播放远程声音、音画同步、发送本机麦克风（支持时） */
function SoundPanel({ s }: { s: RemoteSession }) {
  return (
    <div className="cc-list audio-menu">
      <label className="dd-item toggle">
        <span>
          {t("session.playSound")}
          <span className="muted small block">{audioHint(s)}</span>
        </span>
        <input
          type="checkbox"
          className="switch"
          checked={s.audioEnabled}
          onChange={(e) => s.setAudioEnabled(e.target.checked)}
        />
      </label>
      <label className={`dd-item toggle ${s.audioEnabled ? "" : "disabled"}`}>
        <span>
          {t("session.avSync")}
          <span className="muted small block">{t("session.avSyncHint")}</span>
          <span className="muted small block">{syncHint(s)}</span>
        </span>
        <input
          type="checkbox"
          className="switch"
          checked={s.avSync}
          disabled={!s.audioEnabled}
          onChange={(e) => s.setAvSync(e.target.checked)}
        />
      </label>
      {s.micState !== null && s.micState !== "unsupported" && (
        // 支持麦克风转发时才显示，Windows 缺驱动时也能打开开关触发安装
        <>
          <div className="dd-sep" />
          <label className="dd-item toggle" title={s.micLive ? t("session.micOn") : t("session.mic")}>
            <span>
              {t("mic.send")}
              <span className="muted small block">{micHint(s)}</span>
            </span>
            <input
              type="checkbox"
              className="switch"
              checked={s.micEnabled}
              onChange={(e) => s.setMicEnabled(e.target.checked)}
            />
          </label>
        </>
      )}
    </div>
  );
}

/** 外设：鼠标模式（自动 / 桌面 / 游戏）+ 本机光标；手柄转发开关和手柄列表 */
function PeripheralsPanel({ s, onClose }: { s: RemoteSession; onClose: () => void }) {
  const localCursor = useStore((st) => st.localCursor);
  const softwareCursor = useStore((st) => st.softwareCursor);
  const softwareHint = useId();
  useSyncExternalStore(gamepads.subscribe, gamepads.getVersion);
  const pads = gamepads.pads;
  const game = s.mouseMode === "game";
  const mobileHost = s.hostPlatform === "android" || s.hostPlatform === "ios";
  const hasGamepad = s.gamepadState !== null && pads.length > 0;
  return (
    <div className="cc-list mouse-menu">
      {!mobileHost && (
        // 鼠标：自动 / 桌面 / 游戏（见 input.ts），还有画面里有光标时显不显示本机光标。手机是点触屏的，没有这些
        <>
          <div className="dd-title pop-title">{t("mouse.title")}</div>
          {MOUSE_MODES.map((m) => {
            const Icon = MOUSE_ICONS[m];
            return (
              <button
                key={m}
                className={`dd-item mode ${s.mouseMode === m ? "active" : ""}`}
                onClick={() => {
                  // 在点击里换：游戏模式要马上锁定指针，浏览器只在用户操作里让锁定
                  s.setMouseMode(m);
                  onClose();
                }}
              >
                <Icon size={18} />
                <span>
                  {t(`mouse.${m}`)}
                  <span className="muted small block">{t(`mouse.${m}.hint`)}</span>
                </span>
              </button>
            );
          })}
          <div className="dd-sep" />
          <label className={`dd-item toggle ${game ? "disabled" : ""}`}>
            <span>
              {t("mouse.softwareCursor")}
              <span id={softwareHint} className="muted small block">{t("mouse.softwareCursor.hint")}</span>
            </span>
            <input
              type="checkbox"
              className="switch"
              aria-label={t("mouse.softwareCursor")}
              aria-describedby={softwareHint}
              checked={softwareCursor}
              disabled={game}
              onChange={(e) => store.setSoftwareCursor(e.target.checked)}
            />
          </label>
          <label className={`dd-item toggle ${game ? "disabled" : ""}`}>
            <span>
              {t("mouse.localCursor")}
              <span className="muted small block">{t(game ? "mouse.localCursor.game" : "mouse.localCursor.hint")}</span>
            </span>
            <input
              type="checkbox"
              className="switch"
              checked={localCursor}
              disabled={game}
              onChange={(e) => store.setLocalCursor(e.target.checked)}
            />
          </label>
          <div className="dd-foot muted small">{t("mouse.footer")}</div>
        </>
      )}
      {hasGamepad && (
        // 手柄：对方说了它能不能接、这里也接着手柄（浏览器在手柄上按过键之后才说）时才显示
        <>
          {!mobileHost && <div className="dd-sep" />}
          <label className="dd-item toggle" title={s.gamepadSendable ? t("session.gamepadOn") : t("session.gamepad")}>
            <span>
              {t("gamepad.send")}
              <span className="muted small block">{gamepadHint(s.gamepadState!, s.hostPlatform, s.gamepadDetail)}</span>
            </span>
            <input
              type="checkbox"
              className="switch"
              checked={s.gamepadEnabled}
              onChange={(e) => s.setGamepadEnabled(e.target.checked)}
            />
          </label>
          <div className="dd-sep" />
          <div className="dd-foot muted small">{t("gamepad.pads")}</div>
          {pads.map((p) => (
            <div key={p.pad} className="dd-foot small">
              {t("gamepad.pad", { n: p.pad + 1, name: p.name })}
              {!p.rumble && <span className="muted"> {t("gamepad.noRumble")}</span>}
            </div>
          ))}
          <div className="dd-sep" />
          <div className="dd-foot muted small">{t("gamepad.note")}</div>
        </>
      )}
    </div>
  );
}

/** 工具：快捷键组合（手机是系统操作）、Mac Ctrl/Command 互换、Windows 捕获系统键、剪贴板同步与键入 */
function ToolsPanel({ s, onClose, onToast }: { s: RemoteSession; onClose: () => void; onToast: (text: string) => void }) {
  const swapId = useId();
  const captureSystemKeys = useStore((st) => st.captureSystemKeys);
  const typeClipboard = async () => {
    try {
      const text = await api.localClipboardText();
      if (!text) return onToast(t("session.noClipboard"));
      s.sendText(text);
      onToast(t("session.typed", { n: text.length }));
    } catch (e) {
      onToast(errorText(e));
    }
    s.focus();
  };
  return (
    <div className="cc-list tools-menu">
      <div className="dd-title pop-title" title={t("session.shortcuts")}>
        {t("session.shortcuts")}
      </div>
      {s.hostActions.length > 0
        ? // 手机：系统操作（返回、主页……），对方列出了哪些就显示哪些
          s.hostActions.map((a) => (
            <button
              key={a}
              className="dd-item"
              onClick={() => {
                s.sendSystem(a);
                onClose();
                s.focus();
              }}
            >
              {t(`action.${a}` as const)}
            </button>
          ))
        : combosFor(s.hostPlatform, s.hostOs).map((c) => (
            <button
              key={c.label}
              className="dd-item"
              onClick={() => {
                s.sendCombo(c.keys);
                onClose();
                s.focus();
              }}
            >
              {t(c.label)}
            </button>
          ))}
      {s.canSwapCtrlCommand && (
        <>
          <div className="dd-sep" />
          <label className="dd-item toggle" htmlFor={swapId}>
            <span>{t("session.swapCtrlCommand")}</span>
            <input
              id={swapId}
              aria-describedby={s.hostPlatform === "windows" ? `${swapId}-hint` : undefined}
              type="checkbox"
              className="switch"
              checked={s.swapCtrlCommand}
              onChange={(e) => s.setSwapCtrlCommand(e.target.checked)}
            />
          </label>
          {s.hostPlatform === "windows" && (
            <div id={`${swapId}-hint`} className="dd-foot muted small">{t("session.swapCtrlCommandWindowsHint")}</div>
          )}
        </>
      )}
      {api.kind === "desktop" && OS === "win" && (
        <>
          <div className="dd-sep" />
          <label className="dd-item toggle">
            <span>
              {t("session.captureSystemKeys")}
              <span className="muted small block">{t("session.captureSystemKeysHint")}</span>
            </span>
            <input
              type="checkbox"
              className="switch"
              checked={captureSystemKeys}
              onChange={(e) => store.setCaptureSystemKeys(e.target.checked)}
            />
          </label>
        </>
      )}
      <div className="dd-sep" />
      <div className="dd-title pop-title">{t("session.clipboard")}</div>
      <label className="dd-item toggle">
        <span>
          {t("session.clipSync")}
          <span className="muted small block">{t(api.kind === "web" ? "session.clipSyncHintWeb" : "session.clipSyncHint")}</span>
          <span className="muted small block">{t(api.kind === "web" ? "session.clipFilesHintWeb" : "session.clipFilesHint")}</span>
        </span>
        <input
          type="checkbox"
          className="switch"
          checked={s.clipboardSync}
          onChange={(e) => s.setClipboardSync(e.target.checked)}
        />
      </label>
      <button
        className="dd-item"
        onClick={() => {
          onClose();
          void typeClipboard();
        }}
      >
        <span>
          {t("session.clipType")}
          <span className="muted small block">{t("session.clipTypeHint")}</span>
        </span>
      </button>
    </div>
  );
}
