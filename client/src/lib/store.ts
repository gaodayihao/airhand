// 全局状态：标签（主页 / 多屏总览 / 会话）、设置页、我的设备、本机（被控端）、服务器状态等。
// "我的设备"和桌面版的软件光标开关保存在 config.toml 里；画面增强、本地光标、滚屏方式、悬浮条位置是这台电脑自己显示的偏好，
// 和对方无关，存在 WebView / 浏览器的 localStorage 里；其余只在控制台打开期间有效。
import { useCallback, useSyncExternalStore } from "react";
import { api, type AppInfo, type Codec, type HostState, type PathMode, type PresenceUpdate, type PrivacyMode, type Problem, type QualitySettings, type SavedDevice, type SecurityPrefs, type ServerState, type UpdateStatus } from "./api";
import { decoderSupport } from "./codec";
import type { ExtensionChoice, ResolutionDraft } from "./connection-form";
import { fmtCode } from "./devices";
import { ENHANCE_LEVELS, type EnhanceLevel } from "./enhance";
import { loadDeviceThumbs, loadPinnedCodes, loadThumbStyle, removeDeviceThumb, saveDeviceThumb, savePinnedCodes, saveThumbStyle, togglePinnedCode, type ThumbStyle } from "./home-prefs";
import { SCROLL_STYLES, type ScrollStyle } from "./scroll-style";
import { DEFAULT_PRESET, type PresetId } from "./presets";
import { DEFAULT_PRIVACY_PRESET, parsePreferredMode, parsePrivacyPreset, type PrivacyPresetId } from "./privacy";
import type { FileSession } from "./files_session";
import type { DesktopMode, RemoteSession } from "./session";
import type { TerminalSession } from "./terminal";
import { TOOLBAR_EDGES, type ToolbarEdge } from "./toolbar";

/** 一个标签里的连接：桌面（画面）、终端（terminal.ts）或者独立文件传输（files_session.ts） */
export type Session = RemoteSession | TerminalSession | FileSession;

/** 桌面会话（多屏总览、弹出窗口、画面的设置只管它们） */
export const isDesktop = (s: Session): s is RemoteSession => s.kind === "desktop";

/** "home" = 主页（侧栏 + 设备详情 / 全部设备 / 远程协助），"grid" = 多屏总览，"settings" = 设置，其余为会话 id */
export type View = "home" | "grid" | "settings" | string;

/** 主页右栏的视图：auto 会在有保存设备时显示设备详情、无设备时显示远程协助/连接新设备 */
export type HomeSection = "auto" | "detail" | "grid" | "assist";

/** 设置页的各部分 */
export type SettingsSection = "general" | "host" | "server" | "updates" | "about";

/** 主页上"连接"里正在输入的内容（切到别的标签再回来时还在） */
export interface Draft {
  code: string;
  preset: PresetId;
  /** 只与当前控制码关联，不写入设备记录。 */
  pairing: string;
  /** 当前选择的连接方式。 */
  mode: DesktopMode | "terminal" | "files";
  resolution: ResolutionDraft;
  resolutionError: boolean;
  busy: boolean;
  /** 保存类型而不是文字：切换语言后错误提示也跟着变 */
  error: Problem | null;
}

/** 本次关闭的会话（Ctrl+Shift+T 重新打开最近关闭的一个）。终端/文件没有画质（settings 为 null） */
export interface Recent {
  code: string;
  name: string;
  settings: QualitySettings | null;
  mode: Draft["mode"];
  extension?: ExtensionChoice;
}

const sessionMode = (s: Session): Draft["mode"] =>
  s.kind === "terminal" ? "terminal" : s.kind === "files" ? "files" : s.mode;

/**
 * 等用户确认的操作：关闭窗口会断开所有会话；更换控制码、忘掉配对过的设备、退出 Airhand 都收不回来
 */
export type Confirm =
  | null
  | { kind: "close"; sessions: number }
  | { kind: "newCode" }
  | { kind: "forgetPaired"; n: number }
  | { kind: "endTerminal"; n: number; session?: TerminalSession }
  | { kind: "quit" };

interface State {
  /** 顺序就是标签的顺序（桌面和终端都在里面） */
  sessions: Session[];
  view: View;
  /** 控制台最小化或网页隐藏，只影响视频，不改变选中的标签。 */
  consoleHidden: boolean;
  /** 从哪里打开的设置（关掉设置时回去） */
  settingsFrom: View;
  settingsSection: SettingsSection;
  /** 主页上的连接 */
  draft: Draft;
  /** 每次要求把键盘放到主页的控制码输入框时加一（Ctrl+T、点 +） */
  homeFocus: number;
  homeSection: HomeSection;
  selectedDeviceCode: string | null;
  pinnedCodes: string[];
  deviceThumbs: Record<string, string>;
  thumbStyle: ThumbStyle;
  devicePresence: Record<string, boolean>;
  recent: Recent[];
  /** 我的设备：连接过的电脑，最近连过的在前面 */
  devices: SavedDevice[];
  /** 我的设备能不能保存（桌面版：config.toml）；网页版只在本页面的内存里 */
  devicesSaved: boolean;
  devicesSaveFailed: boolean;
  confirm: Confirm;
  server: ServerState;
  /**
   * 最近一次连不上服务器的原因。断开后会自动重试（状态在 disconnected 和 connecting 之间来回），
   * 重试期间也保留它，界面就不会一会儿显示错误、一会儿又消失；连上后清除
   */
  serverProblem: Problem | null;
  /**
   * 刚在控制台里换了服务器设置：和控制端服务的连接会断开一下、马上重连（见 src-tauri/src/console.rs），
   * 这期间不算离线。连上服务器、出了别的问题（新服务器连不上等）、或者过了一会儿就不再是
   */
  switchingServer: boolean;
  app: AppInfo | null;
  /** 本机的被控端（桌面版）；网页版、还没读到时为 null */
  host: HostState | null;
  /** 自动更新（桌面版）；网页版、还没读到时为 null */
  update: UpdateStatus | null;
  decoders: Codec[];
  webDecoders: Codec[];
  nativeDecoders: Codec[];
  immersive: boolean;
  toolbarEdge: ToolbarEdge;
  /** 画面增强（所有会话通用，见 enhance.ts） */
  enhance: EnhanceLevel;
  /**
   * 对方把光标画进了画面里时（拖动、缩放窗口等）也显示本机的光标：跟手，只是和画面里的那个一起有两个。
   * 关掉时只看画面里的。所有会话通用，默认打开（见 session.ts 的 applyCursor）
   */
  localCursor: boolean;
  /** 在本机用图片代替系统指针，不改变发给对方的坐标或画质设置。 */
  softwareCursor: boolean;
  /** 只在新建会话时读取，断线重连沿用会话内的选择。 */
  playRemoteSound: boolean;
  soundSaveFailed: boolean;
  /** 原始大小显示、画面比窗口大时画面怎么跟着指针移动（所有会话通用，见 scroll-style.ts） */
  scrollStyle: ScrollStyle;
  /** Windows 桌面端：是否在远程画面聚焦时接管 Win / Alt+Tab 等系统快捷键（默认开启） */
  captureSystemKeys: boolean;
  /** 安全设置（所有会话通用，连接时交给被控端，见 session.ts）：首选防窥模式（隐私屏保 / 关闭显示屏） */
  privacyMode: PrivacyMode;
  /** 隐私屏保预设 */
  privacyPreset: PrivacyPresetId;
  /** 连接后自动打开首选防窥模式（默认开） */
  autoPrivacy: boolean;
  /** 连接后让被控端静音（默认开；控制端照样听得到） */
  hostMute: boolean;
  /** 远程结束后恢复被控端的声音设置（默认开；要先开静音） */
  restoreAudioOnEnd: boolean;
  /** 远程结束后让被控端锁屏（默认开） */
  lockOnEnd: boolean;
  /** 默认连接路径偏好（自动 / 优先锁定直连 / 强制中继） */
  pathMode: PathMode;
}

const MAX_RECENT = 8;
const ENHANCE_KEY = "airhand.enhance";
const LOCAL_CURSOR_KEY = "airhand.localCursor";
const SOFTWARE_CURSOR_KEY = "airhand.softwareCursor";
const PLAY_REMOTE_SOUND_KEY = "airhand.playRemoteSound";
const SCROLL_STYLE_KEY = "airhand.scrollStyle";
const CAPTURE_SYSTEM_KEYS_KEY = "airhand.captureSystemKeys";
const PRIVACY_MODE_KEY = "airhand.privacyMode";
const PRIVACY_PRESET_KEY = "airhand.privacyPreset";
const AUTO_PRIVACY_KEY = "airhand.autoPrivacy";
const HOST_MUTE_KEY = "airhand.hostMute";
const RESTORE_AUDIO_KEY = "airhand.restoreAudioOnEnd";
const LOCK_ON_END_KEY = "airhand.lockOnEnd";
const TOOLBAR_EDGE_KEY = "airhand.toolbarEdge";
const PATH_MODE_KEY = "airhand.pathMode";

export const PATH_MODES: readonly PathMode[] = ["auto", "direct", "relay"];

function loadPathMode(): PathMode {
  try {
    const v = globalThis.localStorage?.getItem(PATH_MODE_KEY);
    return PATH_MODES.find((m) => m === v) ?? "auto";
  } catch {
    return "auto";
  }
}

/** 没设置过或无法读取时，仍然从顶部唤出。 */
function loadToolbarEdge(): ToolbarEdge {
  try {
    const v = globalThis.localStorage?.getItem(TOOLBAR_EDGE_KEY);
    return TOOLBAR_EDGES.find((edge) => edge === v) ?? "top";
  } catch {
    return "top";
  }
}

function injectedSecurity(): Partial<SecurityPrefs> | undefined {
  return (globalThis as { __AIRHAND_SECURITY__?: Partial<SecurityPrefs> }).__AIRHAND_SECURITY__;
}

/** 默认开的开关（读不到、没存过都是开，只有存了 "0" 才是关） */
function loadFlag(key: string, injected?: unknown): boolean {
  if (typeof injected === "boolean") return injected;
  try {
    return globalThis.localStorage?.getItem(key) !== "0";
  } catch {
    return true;
  }
}

/** 首选防窥模式（默认隐私屏保） */
export function loadPrivacyMode(): PrivacyMode {
  const inj = injectedSecurity()?.privacyMode;
  if (inj !== undefined) return parsePreferredMode(inj);
  try {
    return parsePreferredMode(globalThis.localStorage?.getItem(PRIVACY_MODE_KEY));
  } catch {
    return parsePreferredMode(null);
  }
}

/** 隐私屏保预设（默认纯黑） */
export function loadPrivacyPreset(): PrivacyPresetId {
  const inj = injectedSecurity()?.privacyPreset;
  if (inj !== undefined) return parsePrivacyPreset(inj);
  try {
    return parsePrivacyPreset(globalThis.localStorage?.getItem(PRIVACY_PRESET_KEY));
  } catch {
    return DEFAULT_PRIVACY_PRESET;
  }
}

export const loadAutoPrivacy = () => loadFlag(AUTO_PRIVACY_KEY, injectedSecurity()?.autoPrivacy);
export const loadHostMute = () => loadFlag(HOST_MUTE_KEY, injectedSecurity()?.hostMute);
export const loadRestoreAudioOnEnd = () => loadFlag(RESTORE_AUDIO_KEY, injectedSecurity()?.restoreAudioOnEnd);
export const loadLockOnEnd = () => loadFlag(LOCK_ON_END_KEY, injectedSecurity()?.lockOnEnd);

/** 上次选的画面增强（读不到就是关） */
export function loadEnhance(): EnhanceLevel {
  try {
    const v = globalThis.localStorage?.getItem(ENHANCE_KEY);
    return ENHANCE_LEVELS.find((l) => l === v) ?? "off";
  } catch {
    return "off";
  }
}

/** 本地光标的设置（读不到就是关闭） */
export function loadLocalCursor(): boolean {
  try {
    return globalThis.localStorage?.getItem(LOCAL_CURSOR_KEY) === "1";
  } catch {
    return false;
  }
}

/** 桌面版的 WebView 是临时的，和外观一样从配置文件注入；网页版才读浏览器存储。 */
const injected = globalThis as {
  __AIRHAND_SOFTWARE_CURSOR__?: boolean;
  __AIRHAND_PLAY_REMOTE_SOUND__?: boolean;
  __AIRHAND_METAL_CODECS__?: unknown;
};
function loadToggle(key: string, saved: boolean | undefined, fallback: boolean): boolean {
  if (typeof saved === "boolean") return saved;
  try {
    const value = globalThis.localStorage?.getItem(key);
    return value === "1" ? true : value === "0" ? false : fallback;
  } catch {
    return fallback;
  }
}

/** 滚屏方式的设置（读不到就是自动滚动） */
export function loadScrollStyle(): ScrollStyle {
  try {
    const v = globalThis.localStorage?.getItem(SCROLL_STYLE_KEY);
    return SCROLL_STYLES.find((m) => m === v) ?? "auto";
  } catch {
    return "auto";
  }
}

/** Windows 系统快捷键接管设置（读不到就是开启） */
export function loadCaptureSystemKeys(): boolean {
  try {
    return globalThis.localStorage?.getItem(CAPTURE_SYSTEM_KEYS_KEY) !== "0";
  } catch {
    return true;
  }
}

/** 记下这台电脑的显示偏好 */
function saveLocal(key: string, value: string): boolean {
  try {
    globalThis.localStorage?.setItem(key, value);
    return true;
  } catch {
    // 存不了（例如浏览器禁用了存储）：只在这次有效
    return false;
  }
}

function persistSecurity() {
  if (typeof api === "undefined") return;
  void api
    .saveSecurityPrefs?.({
      privacyMode: state.privacyMode,
      privacyPreset: state.privacyPreset,
      autoPrivacy: state.autoPrivacy,
      hostMute: state.hostMute,
      restoreAudioOnEnd: state.restoreAudioOnEnd,
      lockOnEnd: state.lockOnEnd,
    })
    ?.catch(() => {});
}

export const emptyDraft = (): Draft => ({
  code: "",
  preset: DEFAULT_PRESET,
  pairing: "",
  mode: "desktop",
  resolution: { local: true, width: "", height: "" },
  resolutionError: false,
  busy: false,
  error: null,
});

let state: State = {
  sessions: [],
  view: "home",
  consoleHidden: false,
  settingsFrom: "home",
  settingsSection: "general",
  draft: emptyDraft(),
  homeFocus: 0,
  homeSection: "auto",
  selectedDeviceCode: null,
  pinnedCodes: typeof loadPinnedCodes === "function" ? loadPinnedCodes() : [],
  deviceThumbs: typeof loadDeviceThumbs === "function" ? loadDeviceThumbs() : {},
  thumbStyle: typeof loadThumbStyle === "function" ? loadThumbStyle() : "painting",
  devicePresence: {},
  recent: [],
  devices: [],
  devicesSaved: false,
  devicesSaveFailed: false,
  confirm: null,
  server: { state: "connecting" },
  serverProblem: null,
  switchingServer: false,
  app: null,
  host: null,
  update: null,
  ...decoderSupport(["h264"], api.kind === "desktop" ? injected.__AIRHAND_METAL_CODECS__ : undefined),
  immersive: false,
  toolbarEdge: loadToolbarEdge(),
  enhance: loadEnhance(),
  localCursor: loadLocalCursor(),
  softwareCursor: loadToggle(SOFTWARE_CURSOR_KEY, injected.__AIRHAND_SOFTWARE_CURSOR__, false),
  playRemoteSound: loadToggle(PLAY_REMOTE_SOUND_KEY, injected.__AIRHAND_PLAY_REMOTE_SOUND__, true),
  soundSaveFailed: false,
  scrollStyle: loadScrollStyle(),
  captureSystemKeys: loadCaptureSystemKeys(),
  privacyMode: loadPrivacyMode(),
  privacyPreset: loadPrivacyPreset(),
  autoPrivacy: loadAutoPrivacy(),
  hostMute: loadHostMute(),
  restoreAudioOnEnd: loadRestoreAudioOnEnd(),
  lockOnEnd: loadLockOnEnd(),
  pathMode: loadPathMode(),
};

const listeners = new Set<() => void>();

/** 换了服务器设置之后最多这么久不算离线（见 switchingServer） */
const SWITCHING_MS = 15_000;
let switchingTimer: ReturnType<typeof setTimeout> | undefined;

function set(patch: Partial<State>) {
  state = { ...state, ...patch };
  syncVisibility();
  for (const l of listeners) l();
}

/** 视频还要看窗口是否隐藏；声音、麦克风和手柄归属只跟随标签。 */
function syncVisibility() {
  for (const s of state.sessions) {
    if (isDesktop(s)) s.setVisible(state.view === "grid" || state.view === s.id, state.consoleHidden);
    s.setForeground(state.view === s.id);
  }
}

/** 多屏总览标签：两台以上（桌面会话，终端不在总览里）才有意义；正在看的时候不消失 */
export const showGrid = (st: State) => {
  const n = st.sessions.filter(isDesktop).length;
  return n >= 2 || (st.view === "grid" && n > 0);
};

/**
 * 给用户看的服务器状态：连不上之后在重试的，连上之前都算离线（不在「离线」和「连接中」之间来回跳）；
 * 只有第一次连接（还没出过问题）时是连接中
 */
export type ServerStatus = "connected" | "connecting" | "offline";
export const serverStatus = (st: State): ServerStatus =>
  st.server.state === "connected" ? "connected" : st.serverProblem ? "offline" : "connecting";

/** 标签栏从左到右的顺序（设置不是标签） */
export function tabOrder(st: State = state): View[] {
  return ["home", ...(showGrid(st) ? ["grid"] : []), ...st.sessions.map((s) => s.id)];
}

/** 有几个控制端正在控制本机（标题栏、主页上提示） */
export const controlledBy = (st: State) =>
  st.host?.available && st.host.runtime === "running" ? st.host.controllers.length : 0;

export const store = {
  get: () => state,
  subscribe: (fn: () => void) => {
    listeners.add(fn);
    return () => listeners.delete(fn);
  },
  setServer: (server: ServerState) => {
    const was = state.server.state;
    // 换服务器时和控制端服务断开的那一下不算问题；连上了、或者新服务器有问题，就照常显示
    const lost = server.state === "disconnected" && server.reason.kind === "consoleLost";
    const switchingServer = state.switchingServer && (server.state === "connecting" || lost);
    const serverProblem =
      server.state === "disconnected"
        ? switchingServer
          ? null
          : server.reason
        : server.state === "connected"
          ? null
          : state.serverProblem;
    set({ server, serverProblem, switchingServer });
    if (server.state === "connected" && was !== "connected") for (const s of state.sessions) s.serverConnected();
  },
  /** 刚在控制台里换了服务器设置：之前的问题是旧服务器的，不算了；重连期间不算离线（见 switchingServer） */
  serverSwitched: () => {
    clearTimeout(switchingTimer);
    switchingTimer = setTimeout(() => {
      if (state.switchingServer) set({ switchingServer: false });
    }, SWITCHING_MS);
    set({ switchingServer: true, serverProblem: null });
  },
  /** 在等的被控端重新上线了（见 RemoteSession.hostOnline） */
  hostOnline: (code: number) => {
    const k = String(code).padStart(6, "0");
    if (state.devicePresence[k] !== true) {
      set({ devicePresence: { ...state.devicePresence, [k]: true } });
    }
    for (const s of state.sessions) s.hostOnline(code);
  },
  setPresence: (updates: PresenceUpdate[]) => {
    if (updates.length === 0) return;
    const next = { ...state.devicePresence };
    let changed = false;
    for (const u of updates) {
      if (next[u.code] !== u.online) {
        next[u.code] = u.online;
        changed = true;
      }
    }
    if (changed) set({ devicePresence: next });
  },
  clearPresence: () => {
    if (Object.keys(state.devicePresence).length > 0) set({ devicePresence: {} });
  },
  setApp: (app: AppInfo) => set({ app }),
  setHost: (host: HostState) => set({ host }),
  setUpdate: (update: UpdateStatus) => set({ update }),
  setWebDecoders: (web: Codec[]) => set(decoderSupport(web, state.nativeDecoders)),
  setConsoleHidden: (consoleHidden: boolean) => {
    if (consoleHidden !== state.consoleHidden) set({ consoleHidden });
  },
  setView: (view: View) => {
    if (view === "settings") return store.openSettings();
    const isSession = state.sessions.some((s) => s.id === view);
    set({ view: isSession || view === "grid" ? view : "home", immersive: isSession ? state.immersive : false });
  },
  setImmersive: (immersive: boolean) => set({ immersive }),
  setToolbarEdge: (toolbarEdge: ToolbarEdge) => {
    if (toolbarEdge === state.toolbarEdge) return;
    saveLocal(TOOLBAR_EDGE_KEY, toolbarEdge);
    set({ toolbarEdge });
  },
  /** 画面增强：记下来，所有会话马上按它重画 */
  setEnhance: (enhance: EnhanceLevel) => {
    if (enhance === state.enhance) return;
    saveLocal(ENHANCE_KEY, enhance);
    set({ enhance });
    for (const s of state.sessions.filter(isDesktop)) s.refreshLayout();
  },
  /** 画面里有光标时显不显示本机的光标：记下来，所有会话马上换指针 */
  setLocalCursor: (localCursor: boolean) => {
    if (localCursor === state.localCursor) return;
    saveLocal(LOCAL_CURSOR_KEY, localCursor ? "1" : "0");
    set({ localCursor });
    for (const s of state.sessions.filter(isDesktop)) s.refreshCursor();
  },
  setSoftwareCursor: (softwareCursor: boolean) => {
    if (softwareCursor === state.softwareCursor) return;
    if (api.saveSoftwareCursor) void api.saveSoftwareCursor(softwareCursor).catch(console.warn);
    else saveLocal(SOFTWARE_CURSOR_KEY, softwareCursor ? "1" : "0");
    set({ softwareCursor });
    for (const s of state.sessions.filter(isDesktop)) s.refreshCursor();
  },
  setPlayRemoteSound: async (playRemoteSound: boolean) => {
    if (playRemoteSound === state.playRemoteSound) return;
    set({ playRemoteSound, soundSaveFailed: false });
    const soundSaveFailed = api.savePlayRemoteSound
      ? await api.savePlayRemoteSound(playRemoteSound).then(() => false, () => true)
      : !saveLocal(PLAY_REMOTE_SOUND_KEY, playRemoteSound ? "1" : "0");
    if (state.playRemoteSound === playRemoteSound && state.soundSaveFailed !== soundSaveFailed) set({ soundSaveFailed });
  },
  /** 滚屏方式：记下来，下一次移动指针时生效 */
  setScrollStyle: (scrollStyle: ScrollStyle) => {
    if (scrollStyle === state.scrollStyle) return;
    saveLocal(SCROLL_STYLE_KEY, scrollStyle);
    set({ scrollStyle });
  },
  /** Windows 控制端接管系统快捷键（Win / Alt+Tab 等） */
  setCaptureSystemKeys: (captureSystemKeys: boolean) => {
    if (captureSystemKeys === state.captureSystemKeys) return;
    saveLocal(CAPTURE_SYSTEM_KEYS_KEY, captureSystemKeys ? "1" : "0");
    set({ captureSystemKeys });
  },
  /** 首选防窥模式（`off` 不存：关掉自动开启用 setAutoPrivacy）：下次连接时用 */
  setPrivacyMode: (mode: PrivacyMode) => {
    const privacyMode = parsePreferredMode(mode);
    if (mode === "off" || privacyMode === state.privacyMode) return;
    saveLocal(PRIVACY_MODE_KEY, privacyMode);
    set({ privacyMode });
    persistSecurity();
  },
  setPrivacyPreset: (id: string) => {
    const privacyPreset = parsePrivacyPreset(id);
    if (privacyPreset === state.privacyPreset) return;
    saveLocal(PRIVACY_PRESET_KEY, privacyPreset);
    set({ privacyPreset });
    persistSecurity();
  },
  setAutoPrivacy: (autoPrivacy: boolean) => {
    if (autoPrivacy === state.autoPrivacy) return;
    saveLocal(AUTO_PRIVACY_KEY, autoPrivacy ? "1" : "0");
    set({ autoPrivacy });
    persistSecurity();
  },
  setHostMute: (hostMute: boolean) => {
    if (hostMute === state.hostMute) return;
    saveLocal(HOST_MUTE_KEY, hostMute ? "1" : "0");
    set({ hostMute });
    persistSecurity();
  },
  /** 关掉静音时这个的值照样记着（再开静音时不用重新设） */
  setRestoreAudioOnEnd: (restoreAudioOnEnd: boolean) => {
    if (restoreAudioOnEnd === state.restoreAudioOnEnd) return;
    saveLocal(RESTORE_AUDIO_KEY, restoreAudioOnEnd ? "1" : "0");
    set({ restoreAudioOnEnd });
    persistSecurity();
  },
  setLockOnEnd: (lockOnEnd: boolean) => {
    if (lockOnEnd === state.lockOnEnd) return;
    saveLocal(LOCK_ON_END_KEY, lockOnEnd ? "1" : "0");
    set({ lockOnEnd });
    persistSecurity();
  },
  setPathMode: (pathMode: PathMode) => {
    if (pathMode === state.pathMode) return;
    saveLocal(PATH_MODE_KEY, pathMode);
    set({ pathMode });
    for (const s of state.sessions.filter(isDesktop)) s.setPathMode(pathMode);
  },

  // ── 标签 ──

  /** 回到主页，键盘放到控制码的输入框里（Ctrl+T、标签栏的 +） */
  goHome: () => set({ view: "home", immersive: false, homeSection: "assist", homeFocus: state.homeFocus + 1 }),
  setHomeSection: (homeSection: HomeSection) => set({ view: "home", immersive: false, homeSection }),
  selectHomeDevice: (code: string) =>
    set({ view: "home", immersive: false, homeSection: "detail", selectedDeviceCode: code }),
  togglePinDevice: (code: string) => {
    const pinnedCodes = togglePinnedCode(state.pinnedCodes, code);
    savePinnedCodes(pinnedCodes);
    set({ pinnedCodes });
  },
  setDeviceThumb: (code: string, dataUrl: string) => {
    const deviceThumbs = saveDeviceThumb(state.deviceThumbs, code, dataUrl);
    if (deviceThumbs !== state.deviceThumbs) {
      set({ deviceThumbs });
      void api.saveDeviceThumb?.(code, dataUrl).catch(console.warn);
    }
  },
  hydrateDeviceThumbs: (thumbs: Record<string, string>) => {
    const merged: Record<string, string> = {};
    for (const [k, v] of Object.entries(thumbs)) {
      if (/^\d{6}$/.test(k) && typeof v === "string" && v.startsWith("data:image/")) {
        merged[k] = v;
      }
    }
    const next = { ...merged, ...state.deviceThumbs };
    if (Object.keys(next).length > 0) set({ deviceThumbs: next });
  },
  removeDeviceThumb: (code: string) => {
    const deviceThumbs = removeDeviceThumb(state.deviceThumbs, code);
    if (deviceThumbs !== state.deviceThumbs) set({ deviceThumbs });
    void api.removeDeviceThumb?.(code).catch(console.warn);
  },
  setThumbStyle: (thumbStyle: ThumbStyle) => {
    saveThumbStyle(thumbStyle);
    set({ thumbStyle });
    void api.saveThumbStyle?.(thumbStyle).catch(console.warn);
  },
  patchDraft: (patch: Partial<Draft>) => set({ draft: { ...state.draft, ...patch } }),
  /** 打开设置（`section`：直接到那一部分）。再打开一次是关掉 */
  openSettings: (section?: SettingsSection) => {
    if (state.view === "settings" && !section) return store.closeSettings();
    set({
      view: "settings",
      settingsFrom: state.view === "settings" ? state.settingsFrom : state.view,
      settingsSection: section ?? state.settingsSection,
      immersive: false,
    });
  },
  setSettingsSection: (settingsSection: SettingsSection) => set({ settingsSection }),
  /** 关掉设置：回到打开它之前的地方（那个会话已经关了的话回主页） */
  closeSettings: () => {
    if (state.view !== "settings") return;
    const back = state.settingsFrom;
    const ok = back === "grid" ? showGrid(state) : state.sessions.some((s) => s.id === back);
    set({ view: ok ? back : "home" });
  },
  /** 连上了：清空控制码，保留画质。连续打开仅观看会话时不能自动切回控制。 */
  add: (s: Session) =>
    set({
      sessions: [...state.sessions, s],
      view: s.id,
      draft: { ...emptyDraft(), preset: state.draft.preset, resolution: state.draft.resolution,
        mode: isDesktop(s) && (s.initialMode === "viewOnly" || s.extension) ? s.initialMode : "desktop" },
      recent: state.recent.filter((r) => r.code !== s.code || r.mode !== sessionMode(s)),
    }),
  /** 关闭会话标签（断开连接）。和浏览器一样，关掉当前标签后显示右边的，没有就显示左边的 */
  remove: (id: string) => {
    const idx = state.sessions.findIndex((s) => s.id === id);
    if (idx < 0) return;
    const s = state.sessions[idx];
    s.dispose();
    const sessions = state.sessions.filter((x) => x.id !== id);
    const settings = isDesktop(s) ? s.settings : null;
    const mode = sessionMode(s);
    const recent: Recent[] = [
      { code: s.code, name: s.hostName, settings, mode, extension: isDesktop(s) ? s.extension : undefined },
      ...state.recent.filter((r) => r.code !== s.code || r.mode !== mode),
    ].slice(0, MAX_RECENT);
    let { view } = state;
    if (view === id || (view === "grid" && !sessions.some(isDesktop))) {
      view = sessions[idx]?.id ?? sessions[idx - 1]?.id ?? "home";
    }
    set({ sessions, view, recent, immersive: view === state.view ? state.immersive : false });
  },
  /** 拖动标签：把会话移到第 `to` 个（只在会话之间排序） */
  move: (id: string, to: number) => {
    const from = state.sessions.findIndex((s) => s.id === id);
    if (from < 0 || from === to || to < 0 || to >= state.sessions.length) return;
    const sessions = [...state.sessions];
    const [s] = sessions.splice(from, 1);
    sessions.splice(to, 0, s);
    set({ sessions });
  },
  /** 切到相邻的标签（循环） */
  cycle: (delta: number) => {
    const tabs = tabOrder();
    const i = tabs.indexOf(state.view);
    store.setView(tabs[(i + delta + tabs.length) % tabs.length]);
  },
  /** Ctrl+1…8 切到第 n 个标签，Ctrl+9 切到最后一个（和浏览器一样） */
  selectTab: (n: number) => {
    const tabs = tabOrder();
    const v = n >= 9 ? tabs[tabs.length - 1] : tabs[n - 1];
    if (v) store.setView(v);
  },
  setDevices: (devices: SavedDevice[], saved = state.devicesSaved) => set({ devices, devicesSaved: saved }),

  setConfirm: (confirm: Confirm) => set({ confirm }),
};

export function useStore<T>(select: (s: State) => T): T {
  return useSyncExternalStore(store.subscribe, () => select(state));
}

/** 会话显示的名字：在我的设备里起过名字就用它，否则用对方的设备名，都没有就是控制码 */
export function useSessionTitle(s: Session): string {
  const alias = useStore((st) => st.devices.find((d) => d.code === s.code)?.alias ?? null);
  const name = alias || s.hostName || fmtCode(s.code);
  return s.kind === "terminal" && s.number !== null ? `#${s.number} · ${name}` : name;
}

/** 订阅单个会话的变化 */
export function useSession(s: Session | undefined): number {
  const sub = useCallback(
    (fn: () => void) => {
      if (!s) return () => {};
      const off = s.subscribe(fn);
      return () => void off();
    },
    [s],
  );
  const get = useCallback(() => (s ? s.getVersion() : 0), [s]);
  return useSyncExternalStore(sub, get);
}
