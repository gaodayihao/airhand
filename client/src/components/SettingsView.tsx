// 设置：齿轮按钮打开，占满窗口（不是弹出层），左边是各部分，右边是内容。Esc 或"返回"回到原来的页面。
//
// * 通用：外观（跟随系统 / 浅色 / 深色）、全屏悬浮条位置、语言、本机名称；
// * 本机（桌面版）：被控端的选项（开机自动启动、结束远程后锁屏、允许远程终端……）、控制码和配对码的更换、忘掉配对过的设备。
//   以前这些都在托盘菜单里；
// * 服务器：连接状态、地址和证书指纹（桌面版可以改）；
// * 更新（桌面版，有更新源的构建才有）；
// * 关于：版本、配置文件、快捷键、卸载（macOS）、退出 Airhand。
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { api, toProblem, type ExtraRelay, type HostState, type PathMode, type Problem, type ServerConfig, type UpdateChannel, type UpdateStatus } from "../lib/api";
import { hostAction } from "../lib/actions";
import { setLang, t, useLang, useT, type Lang, type MsgKey } from "../lib/i18n";
import { problemText, updateProblemText } from "../lib/messages";
import { OS } from "../lib/platform";
import { normalizeFingerprint, validServer } from "../lib/server-config";
import { serverStatus, store, useStore, PATH_MODES, type SettingsSection } from "../lib/store";
import { THEMES, setThemePref, useResolvedTheme, useThemePref, type ThemePref } from "../lib/theme";
import { THUMB_STYLES, applyThumbFilter, type ThumbStyle } from "../lib/thumb-filter";
import {
  IconArrowLeft,
  IconCheck,
  IconContrast,
  IconCopy,
  IconDownload,
  IconEye,
  IconInfo,
  IconLogOut,
  IconMonitor,
  IconMoon,
  IconRefresh,
  IconServer,
  IconSettings,
  IconShield,
  IconSun,
  IconTrash,
  IconWarn,
} from "./Icons";
import { Logo } from "./Logo";
import { PairingCode } from "./PairingCode";
import { ToolbarPositionPicker } from "./SessionToolbar";

const SECTIONS: { id: SettingsSection; label: MsgKey; icon: typeof IconSettings }[] = [
  { id: "general", label: "settings.general", icon: IconSettings },
  { id: "host", label: "settings.host", icon: IconMonitor },
  { id: "server", label: "settings.server", icon: IconServer },
  { id: "updates", label: "settings.updates", icon: IconDownload },
  { id: "about", label: "settings.about", icon: IconInfo },
];

export function SettingsView() {
  const t = useT();
  const current = useStore((s) => s.settingsSection);
  const host = useStore((s) => s.host);
  const update = useStore((s) => s.update);
  const hasHost = !!api.host && !!host?.available;
  const hasUpdates = !!api.updates && !!update?.enabled;
  const shown = SECTIONS.filter((s) => (s.id === "host" ? hasHost : s.id === "updates" ? hasUpdates : true));
  // 这一部分没有了（例如网页版没有本机）：显示第一部分
  const section = shown.some((s) => s.id === current) ? current : "general";

  // Esc 回到原来的页面（正在输入、弹出层或对话框开着时不算）
  useEffect(() => {
    const esc = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const el = document.activeElement;
      if (e.isComposing || e.keyCode === 229 || el instanceof HTMLTextAreaElement) return;
      if (el instanceof HTMLInputElement && !["checkbox", "radio"].includes(el.type)) return;
      if (document.querySelector("dialog[open], .popover")) return;
      store.closeSettings();
    };
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, []);

  return (
    <div className="settings">
      <nav className="settings-nav" aria-label={t("settings.title")}>
        <button className="settings-back" onClick={store.closeSettings}>
          <IconArrowLeft size={16} />
          <span>{t("settings.back")}</span>
        </button>
        <div className="settings-nav-title">{t("settings.title")}</div>
        {shown.map((s) => (
          <button
            key={s.id}
            className={`nav-item ${section === s.id ? "active" : ""}`}
            aria-current={section === s.id ? "page" : undefined}
            onClick={() => store.setSettingsSection(s.id)}
          >
            <s.icon size={16} />
            <span>{t(s.label)}</span>
            {s.id === "updates" && update?.state === "available" && <span className="nav-dot" />}
          </button>
        ))}
      </nav>
      <div className="settings-body" key={section}>
        <div className="settings-page">
          {section === "general" && <GeneralPage />}
          {section === "host" && host && <HostPage host={host} />}
          {section === "server" && <ServerPage />}
          {section === "updates" && update && <UpdatesPage u={update} />}
          {section === "about" && <AboutPage />}
        </div>
      </div>
    </div>
  );
}

// ───────────────────────── 通用的小部件 ─────────────────────────

function Group({ title, children, foot }: { title?: string; children: ReactNode; foot?: ReactNode }) {
  return (
    <section className="group">
      {title && <h2 className="group-title">{title}</h2>}
      <div className="rows">{children}</div>
      {foot && <div className="group-foot">{foot}</div>}
    </section>
  );
}

function Row({ title, desc, children, stack }: { title: ReactNode; desc?: ReactNode; children?: ReactNode; stack?: boolean }) {
  return (
    <div className={`row ${stack ? "stack" : ""}`}>
      <div className="row-text">
        <div className="row-title">{title}</div>
        {desc && <div className="row-desc">{desc}</div>}
      </div>
      {children && <div className="row-control">{children}</div>}
    </div>
  );
}

/**
 * 一个开关。改了之后先显示新的值，等 Rust 那边改好了（状态跟着变）再以它为准；一直没变（没改成）就过一会儿退回去
 */
function ToggleRow({
  title,
  desc,
  checked,
  disabled,
  waitForHost = false,
  onChange,
  children,
}: {
  title: string;
  desc?: ReactNode;
  checked: boolean;
  disabled?: boolean;
  /** 权限设置不能在被控服务确认前显示为已生效。 */
  waitForHost?: boolean;
  onChange: (on: boolean) => void;
  children?: ReactNode;
}) {
  const id = useId();
  const [pending, setPending] = useState<boolean | null>(null);
  useEffect(() => {
    if (pending !== null && checked === pending) setPending(null);
  }, [checked, pending]);
  useEffect(() => {
    if (pending === null) return;
    const timer = window.setTimeout(() => setPending(null), 5000);
    return () => clearTimeout(timer);
  }, [pending]);
  return (
    <div className={`row ${disabled ? "disabled" : ""}`}>
      <div className="row-text">
        <label className="row-title" htmlFor={id}>
          {title}
        </label>
        {desc && <div className="row-desc" id={`${id}-hint`}>{desc}</div>}
        {children}
      </div>
      <div className="row-control">
        <input
          id={id}
          type="checkbox"
          {...{ switch: "" }}
          role="switch"
          aria-describedby={desc ? `${id}-hint` : undefined}
          className="switch"
          checked={waitForHost ? checked : pending ?? checked}
          disabled={disabled || (waitForHost && pending !== null)}
          onChange={(e) => {
            setPending(e.target.checked);
            onChange(e.target.checked);
          }}
        />
      </div>
    </div>
  );
}

/** 复制一段文字，复制好了显示一会儿"已复制" */
function CopyButton({ text }: { text: string }) {
  const t = useT();
  const [done, setDone] = useState(false);
  useEffect(() => {
    if (!done) return;
    const timer = window.setTimeout(() => setDone(false), 1500);
    return () => clearTimeout(timer);
  }, [done]);
  return (
    <button
      className={`ghost-btn small ${done ? "done" : ""}`}
      onClick={() =>
        void navigator.clipboard?.writeText(text).then(
          () => setDone(true),
          () => {},
        )
      }
    >
      {done ? <IconCheck size={14} /> : <IconCopy size={14} />}
      <span>{t(done ? "common.copied" : "common.copy")}</span>
    </button>
  );
}

// ───────────────────────── 通用 ─────────────────────────

function GeneralPage() {
  const t = useT();
  const app = useStore((s) => s.app);
  const playRemoteSound = useStore((s) => s.playRemoteSound);
  const soundSaveFailed = useStore((s) => s.soundSaveFailed);
  const web = api.kind === "web";
  return (
    <>
      <h1 className="page-title">{t("settings.general")}</h1>
      <Group title={t("settings.appearance")}>
        <div className="row stack">
          <ThemePicker />
        </div>
        <div className="row stack">
          <ThumbStylePicker />
        </div>
        <Row title={t("toolbar.position")} desc={t("toolbar.hint")}>
          <ToolbarPositionPicker />
        </Row>
      </Group>
      <Group>
        <ToggleRow
          title={t("settings.playRemoteSound")}
          desc={
            <>
              <div>{t("settings.playRemoteSoundHint")}</div>
              {soundSaveFailed && <div className="field-error">{t("settings.soundSaveFailed")}</div>}
            </>
          }
          checked={playRemoteSound}
          onChange={(on) => void store.setPlayRemoteSound(on)}
        />
      </Group>
      <Group title={t("settings.language")}>
        <Row title="Language / 语言">
          <LangSwitch />
        </Row>
      </Group>
      <Group>
        <Row title={t("settings.name")} desc={t(web ? "settings.nameHintWeb" : "settings.nameHint")}>
          <span className="row-value" title={app?.hostname}>
            {app?.hostname || t("common.thisComputer")}
          </span>
        </Row>
      </Group>
    </>
  );
}

const THEME_ICONS: Record<ThemePref, typeof IconSun> = { system: IconContrast, light: IconSun, dark: IconMoon };

/** 外观：三个选项，每个带一小块预览。跟随系统时写出系统现在是什么 */
function ThemePicker() {
  const t = useT();
  const pref = useThemePref();
  const resolved = useResolvedTheme();
  const choose = (p: ThemePref) => {
    setThemePref(p);
    void api.setTheme(p);
  };
  return (
    <div className="theme-picker">
      <div className="theme-options" role="radiogroup" aria-label={t("settings.appearance")}>
        {THEMES.map((p) => {
          const Icon = THEME_ICONS[p];
          return (
            <label key={p} className={`theme-option ${pref === p ? "active" : ""}`}>
              <input type="radio" className="visually-hidden" name="theme" value={p} checked={pref === p} onChange={() => choose(p)} />
              <span className={`theme-preview ${p}`} aria-hidden>
                <span className="tp-bar" />
                <span className="tp-card" />
                <span className="tp-card" />
              </span>
              <span className="theme-label">
                <Icon size={15} />
                {t(`theme.${p}`)}
              </span>
            </label>
          );
        })}
      </div>
      {pref === "system" && <div className="row-desc">{t(`theme.systemNow.${resolved}`)}</div>}
    </div>
  );
}

const THUMB_STYLE_ICONS: Record<ThumbStyle, typeof IconShield> = {
  painting: IconShield,
  frosted: IconContrast,
  original: IconEye,
};

function drawThumbPreviewScene(ctx: CanvasRenderingContext2D, w: number, h: number): void {
  const bg = ctx.createLinearGradient(0, 0, w, h);
  bg.addColorStop(0, "#cfe8f7");
  bg.addColorStop(1, "#dbe4ff");
  ctx.fillStyle = bg;
  ctx.fillRect(0, 0, w, h);

  // 桌面窗口外框
  ctx.fillStyle = "#ffffff";
  ctx.strokeStyle = "#cbd5e1";
  ctx.lineWidth = 1.5;
  ctx.beginPath();
  ctx.roundRect(18, 13, w - 36, h - 26, 8);
  ctx.fill();
  ctx.stroke();

  // 侧边栏
  ctx.save();
  ctx.beginPath();
  ctx.roundRect(18, 13, 66, h - 26, [8, 0, 0, 8]);
  ctx.fillStyle = "#f1f5f9";
  ctx.fill();
  ctx.restore();

  // 顶栏
  ctx.save();
  ctx.beginPath();
  ctx.roundRect(18, 13, w - 36, 20, [8, 8, 0, 0]);
  ctx.fillStyle = "#f8fafc";
  ctx.fill();
  ctx.restore();

  ctx.strokeStyle = "#e2e8f0";
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(18, 33);
  ctx.lineTo(w - 18, 33);
  ctx.moveTo(84, 33);
  ctx.lineTo(84, h - 13);
  ctx.stroke();

  // 窗口控制点
  const dots = ["#f87171", "#fbbf24", "#34d399"];
  dots.forEach((color, idx) => {
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.arc(30 + idx * 9, 23, 2.7, 0, Math.PI * 2);
    ctx.fill();
  });

  // 侧边栏条目
  ctx.fillStyle = "#dbeafe";
  ctx.beginPath();
  ctx.roundRect(24, 42, 54, 15, 4);
  ctx.fill();
  ctx.fillStyle = "#1e3a8a";
  ctx.font = "600 9px sans-serif";
  ctx.fillText("Desktop", 29, 53);
  ctx.fillStyle = "#64748b";
  ctx.font = "500 9px sans-serif";
  ctx.fillText("Terminal", 29, 71);
  ctx.fillText("Notes", 29, 87);

  // 右侧插画/图表卡片（展示非文字轮廓）
  ctx.fillStyle = "#1e293b";
  ctx.beginPath();
  ctx.roundRect(196, 44, 54, 48, 6);
  ctx.fill();
  ctx.fillStyle = "#f59e0b";
  ctx.beginPath();
  ctx.arc(217, 65, 11, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = "#38bdf8";
  ctx.beginPath();
  ctx.arc(232, 74, 8, 0, Math.PI * 2);
  ctx.fill();

  // 左侧模拟敏感文字（展示防泄露效果）
  ctx.fillStyle = "#0f172a";
  ctx.font = "700 12px sans-serif";
  ctx.fillText("Project Plan", 95, 54);
  ctx.fillStyle = "#334155";
  ctx.font = "500 9.5px monospace";
  ctx.fillText("10.0.0.12:8080", 95, 72);
  ctx.fillText("Token: sk-live", 95, 86);
  ctx.fillText("Meeting 15:30", 95, 100);
}

function ThumbStylePreview({ style }: { style: ThumbStyle }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) return;
    drawThumbPreviewScene(ctx, canvas.width, canvas.height);
    if (style !== "original") {
      const img = ctx.getImageData(0, 0, canvas.width, canvas.height);
      applyThumbFilter(img.data, canvas.width, canvas.height, style, { radius: 3, dispRadius: 2.5 });
      ctx.putImageData(img, 0, 0);
    }
  }, [style]);
  return <canvas ref={ref} className="thumb-style-preview" width={280} height={140} aria-hidden />;
}

/** 设备缩略图风格：三个带实时处理示例图的选项 */
function ThumbStylePicker() {
  const t = useT();
  const style = useStore((s) => s.thumbStyle);
  return (
    <div className="theme-picker">
      <div className="row-text">
        <div className="row-title">{t("thumbStyle.title")}</div>
        <div className="row-desc">{t("thumbStyle.hint")}</div>
      </div>
      <div className="theme-options" role="radiogroup" aria-label={t("thumbStyle.title")}>
        {THUMB_STYLES.map((s) => {
          const Icon = THUMB_STYLE_ICONS[s];
          return (
            <label key={s} className={`theme-option ${style === s ? "active" : ""}`}>
              <input
                type="radio"
                className="visually-hidden"
                name="thumbStyle"
                value={s}
                checked={style === s}
                onChange={() => store.setThumbStyle(s)}
              />
              <ThumbStylePreview style={s} />
              <span className="theme-label">
                <Icon size={15} />
                {t(`thumbStyle.${s}`)}
              </span>
            </label>
          );
        })}
      </div>
    </div>
  );
}

/** 每个选项都用它自己的语言书写，看不懂当前语言的人也能找到 */
const LANGS: { id: Lang; label: string }[] = [
  { id: "zh", label: "简体中文" },
  { id: "en", label: "English" },
];

export function LangSwitch() {
  const lang = useLang();
  const choose = (l: Lang) => {
    setLang(l);
    // 同步给 Rust 端：托盘菜单、之后产生的提示与错误
    void api.setLanguage(l);
  };
  return (
    <div className="segmented" role="group" aria-label="Language / 语言">
      {LANGS.map((l) => (
        <button key={l.id} className={lang === l.id ? "active" : ""} aria-pressed={lang === l.id} onClick={() => choose(l.id)}>
          {l.label}
        </button>
      ))}
    </div>
  );
}

// ───────────────────────── 本机 ─────────────────────────

function HostPage({ host }: { host: HostState }) {
  const t = useT();
  const awdl = host.pauseAwdl;
  const autostart = host.autostart;
  const waylandHint = useId();
  const running = host.runtime === "running";
  // macOS 的登录项也能在系统设置里改。只在进入本页、切回本页时查，不在后台轮询。
  useEffect(() => {
    if (OS !== "mac") return;
    const refresh = () => hostAction({ cmd: "refreshAutostart" });
    refresh();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, []);

  const autostartTitle = OS === "win" && !host.userInstall ? t("autostart.service") : t("autostart.user");
  const autostartHint =
    autostart?.note === "notInstalled"
      ? t("autostart.notInstalled")
      : autostart?.note === "needsApproval"
        ? t("autostart.needsApproval")
        : OS === "mac"
          ? t("autostart.macHint")
          : t(host.userInstall ? "autostart.userHint" : "autostart.serviceHint");
  return (
    <>
      <h1 className="page-title">{t("settings.host")}</h1>
      {host.userInstall && (
        <div className="alert">
          <IconInfo size={16} />
          <span className="alert-text">{t("settings.userInstall")}</span>
        </div>
      )}

      {autostart && (
        <Group title={t("settings.startup")}>
          <ToggleRow
            title={autostartTitle}
            desc={autostartHint}
            checked={autostart.on}
            disabled={!autostart.enabled}
            onChange={(on) => hostAction({ cmd: "setAutostart", on })}
          />
        </Group>
      )}

      {(host.viewOnly != null || host.remoteTerminal !== null || host.waylandMode || host.virtualDisplayGpu != null || host.preventSleep !== null || awdl) && (
        <Group title={t("settings.remote")}>
          {host.viewOnly != null && (
            <ToggleRow
              title={t("host.viewOnly")}
              desc={t("host.viewOnlyHint")}
              checked={host.viewOnly}
              waitForHost
              onChange={(on) => hostAction({ cmd: "setViewOnly", on })}
            />
          )}
          {host.remoteTerminal !== null && (
            <ToggleRow
              title={t("remoteTerminal.title")}
              desc={t(host.viewOnly ? "remoteTerminal.viewOnly" : "remoteTerminal.hint")}
              checked={!host.viewOnly && host.remoteTerminal}
              disabled={!!host.viewOnly}
              onChange={(on) => hostAction({ cmd: "setRemoteTerminal", on })}
            />
          )}
          {host.waylandMode && (
            <Row title={t("wayland.title")} desc={<span id={waylandHint}>{t("wayland.hint")}</span>} stack>
              <div className="segmented wrap" role="group" aria-label={t("wayland.title")} aria-describedby={waylandHint}>
                {(["portal", "remember", "wlr"] as const).map((mode) => (
                  <button
                    key={mode}
                    type="button"
                    className={host.waylandMode === mode ? "active" : ""}
                    aria-pressed={host.waylandMode === mode}
                    onClick={() => hostAction({ cmd: "setWaylandMode", mode })}
                  >
                    {t(`wayland.${mode}`)}
                  </button>
                ))}
              </div>
            </Row>
          )}
          {host.virtualDisplayGpu != null && <VirtualDisplayGpuRow value={host.virtualDisplayGpu} />}
          {host.preventSleep !== null && (
            <ToggleRow
              title={t("preventSleep.title")}
              desc={t("preventSleep.hint")}
              checked={host.preventSleep}
              onChange={(on) => hostAction({ cmd: "setPreventSleep", on })}
            />
          )}
          {awdl && (
            <ToggleRow
              title={t("pauseAwdl.title")}
              desc={t("pauseAwdl.hint")}
              checked={awdl.on}
              disabled={awdl.busy}
              onChange={(on) => hostAction({ cmd: "setPauseAwdl", on })}
            >
              {awdl.busy ? (
                <div className="row-status">
                  <span className="spinner tiny" />
                  {t("pauseAwdl.busy")}
                </div>
              ) : awdl.problem ? (
                <div className="row-status warn">
                  <IconWarn size={14} />
                  {t(`pauseAwdl.${awdl.problem}`)}
                  <button className="text-btn" onClick={() => hostAction({ cmd: "repairAwdl" })}>
                    {t("pauseAwdl.repair")}
                  </button>
                </div>
              ) : (
                awdl.paused && <div className="row-status good">{t("pauseAwdl.paused")}</div>
              )}
            </ToggleRow>
          )}
        </Group>
      )}

      {running && (
        <Group title={t("settings.security")}>
          <Row title={t("host.code")} desc={t("security.codeHint")}>
            {host.code && <span className="row-value mono">{`${host.code.slice(0, 3)} ${host.code.slice(3)}`}</span>}
            <button className="ghost-btn small" disabled={!host.code} onClick={() => store.setConfirm({ kind: "newCode" })}>
              <IconRefresh size={14} />
              {t("common.change")}
            </button>
          </Row>
          <Row title={t("host.pairing")} desc={t("security.pairingHint")}>
            {host.pairing && !host.pairingLocked && <PairingCode value={host.pairing} />}
            <button className="ghost-btn small" onClick={() => hostAction({ cmd: "newPairing" })}>
              <IconRefresh size={14} />
              {t("common.change")}
            </button>
          </Row>
          <Row
            title={t("security.paired")}
            desc={host.paired > 0 ? t("security.pairedCount", { n: host.paired }) : t("security.pairedNone")}
          >
            <button
              className="danger-ghost small"
              disabled={host.paired === 0}
              onClick={() => store.setConfirm({ kind: "forgetPaired", n: host.paired })}
            >
              {t("security.forget")}
            </button>
          </Row>
        </Group>
      )}
    </>
  );
}

/** 选项来自本机 DXGI，已保存的值以被控端回报的为准（为所有用户安装时由服务写配置）。 */
function VirtualDisplayGpuRow({ value }: { value: string }) {
  const t = useT();
  const id = useId();
  const [list, setList] = useState<string[] | "failed" | null>(null);
  const [pending, setPending] = useState<string | null>(null);
  const saving = useRef<string | null>(null);
  const [saveFailed, setSaveFailed] = useState(false);
  useEffect(() => {
    if (list !== null) return;
    let current = true;
    void api.host!.virtualDisplayGpus().then(
      (names) => {
        if (current) setList(names);
      },
      () => {
        if (current) setList("failed");
      },
    );
    return () => {
      current = false;
    };
  }, [list]);

  // 方向键连续选择时不禁用下拉框（会丢焦点）。上次保存确认后只发最后一次选择。
  useEffect(() => {
    if (pending === null) return;
    if (saving.current === value) saving.current = null;
    if (saving.current === null) {
      if (pending === value) {
        setPending(null);
        return;
      }
      saving.current = pending;
      hostAction({ cmd: "setVirtualDisplayGpu", gpu: pending });
    }
    const timer = window.setTimeout(() => {
      saving.current = null;
      setPending(null);
      setSaveFailed(true);
    }, 5000);
    return () => clearTimeout(timer);
  }, [pending, value]);

  // 手写配置可能大小写不同；显卡拔掉时也保留原选择，不能误显示为“自动”。
  const names = Array.isArray(list) ? list : [];
  const selected = pending ?? value;
  const key = selected.trim().toLowerCase();
  const match = ["", "default", ...names].find((name) => name.trim().toLowerCase() === key);
  let warning: MsgKey | null = null;
  if (saveFailed) warning = "displayGpu.saveFailed";
  else if (list === "failed") warning = "displayGpu.loadFailed";
  else if (list && match === undefined) warning = "displayGpu.missing";
  return (
    <div className="row stack">
      <div className="row-text">
        <label className="row-title" htmlFor={id}>
          {t("displayGpu.title")}
        </label>
        <div className="row-desc" id={`${id}-hint`}>
          {t("displayGpu.hint")}
        </div>
        <div id={`${id}-status`} role="status">
          {warning && (
            <div className="row-status warn">
              <IconWarn size={14} />
              {t(warning)}
            </div>
          )}
        </div>
      </div>
      <div className="row-control">
        <select
          className="display-gpu"
          id={id}
          name="virtual_display_gpu"
          aria-describedby={`${id}-hint ${id}-status`}
          value={match ?? selected}
          disabled={list === null}
          aria-busy={pending !== null}
          onChange={(e) => {
            setSaveFailed(false);
            setPending(e.target.value);
          }}
        >
          <option value="">{t("displayGpu.auto")}</option>
          <option value="default">{t("displayGpu.default")}</option>
          {match === undefined && <option value={selected} disabled>{selected}</option>}
          {names.map((name) => (
            <option key={name} value={name}>{name}</option>
          ))}
        </select>
        <button
          type="button"
          className="ghost-btn small"
          aria-label={t("displayGpu.refresh")}
          title={t("displayGpu.refresh")}
          disabled={list === null || pending !== null}
          onClick={() => {
            setList(null);
            setSaveFailed(false);
          }}
        >
          {list === null || pending !== null ? <span className="spinner tiny" /> : <IconRefresh size={15} />}
        </button>
      </div>
    </div>
  );
}

// ───────────────────────── 服务器 ─────────────────────────

function ServerPage() {
  const t = useT();
  const status = useStore(serverStatus);
  const server = useStore((s) => s.server);
  const problem = useStore((s) => s.serverProblem);
  const switching = useStore((s) => s.switchingServer);
  const app = useStore((s) => s.app);
  const pathMode = useStore((s) => s.pathMode);
  const [editing, setEditing] = useState(false);
  // 刚换了服务器设置、和控制端服务断开的那一下也写"正在连接"
  const state = switching && server.state === "disconnected" ? "connecting" : server.state;
  const tone = status === "connected" ? "good" : status === "connecting" ? "warn" : "bad";
  return (
    <>
      <h1 className="page-title">{t("settings.server")}</h1>
      <Group
        title={t("server.title")}
        foot={
          <>
            {t("server.hint")}
            {api.kind === "web" && <span className="block">{t("server.webHint")}</span>}
          </>
        }
      >
        <Row
          title={t(`server.${state}`)}
          desc={
            problem && status !== "connected" ? (
              <>
                {problemText(problem)}
                <span className="block">{t(server.state === "connecting" ? "server.retrying" : "server.retryLater")}</span>
              </>
            ) : undefined
          }
        >
          <span className={`status-pill ${tone} ${server.state === "connecting" ? "trying" : ""}`}>
            <span className="dot" />
            {t(`server.short.${status}`)}
          </span>
        </Row>
        {app &&
          (editing && api.serverSettings ? (
            <div className="row stack">
              <ServerForm
                onCancel={() => setEditing(false)}
                onSaved={(cfg, changed) => {
                  setEditing(false);
                  if (changed) store.serverSwitched();
                  store.setApp({ ...app, server: cfg.server, pinned: cfg.fingerprint !== "" });
                }}
              />
            </div>
          ) : (
            <Row
              title={t("server.address")}
              desc={
                <>
                  <span className="mono">{app.server}</span>
                  {!app.pinned && (
                    <span className="badge warn" title={t("server.unpinnedHint")}>
                      {t("server.unpinned")}
                    </span>
                  )}
                </>
              }
            >
              {api.serverSettings && (
                <button className="ghost-btn small" onClick={() => setEditing(true)}>
                  {t("server.edit")}
                </button>
              )}
            </Row>
          ))}
        <Row title={t("pathMode.title")} desc={t(`pathMode.desc.${pathMode}`)}>
          <div className="segmented" role="group" aria-label={t("pathMode.title")}>
            {PATH_MODES.map((m: PathMode) => (
              <button
                key={m}
                className={pathMode === m ? "active" : ""}
                aria-pressed={pathMode === m}
                onClick={() => store.setPathMode(m)}
              >
                {t(`pathMode.${m}`)}
              </button>
            ))}
          </div>
        </Row>
      </Group>
      {api.extraRelays && <ExtraRelaysSection primaryServer={app?.server ?? ""} />}
    </>
  );
}

function ExtraRelaysSection({ primaryServer }: { primaryServer: string }) {
  const t = useT();
  const extraApi = api.extraRelays!;
  const [relays, setRelays] = useState<ExtraRelay[]>([]);
  const [adding, setAdding] = useState(false);
  const [serverDraft, setServerDraft] = useState("");
  const [fpDraft, setFpDraft] = useState("");
  const [nameDraft, setNameDraft] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    void extraApi.get().then((list) => {
      if (alive) setRelays(list);
    }).catch(() => {});
    return () => {
      alive = false;
    };
  }, [extraApi]);

  const persist = async (next: ExtraRelay[]) => {
    setBusy(true);
    setError(null);
    try {
      const saved = await extraApi.set(next);
      setRelays(saved);
      return true;
    } catch (e) {
      setError(problemText(toProblem(e)));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const add = async () => {
    const trimmed = serverDraft.trim();
    const fp = normalizeFingerprint(fpDraft);
    if (!validServer(trimmed)) {
      setError(t("server.invalidAddress"));
      return;
    }
    if (fp === null) {
      setError(t("server.invalidFingerprint"));
      return;
    }
    const lower = trimmed.toLowerCase();
    if (
      lower === primaryServer.trim().toLowerCase() ||
      relays.some((r) => r.server.toLowerCase() === lower)
    ) {
      setError(t("server.extraDuplicate"));
      return;
    }
    const ok = await persist([
      ...relays,
      { server: trimmed, fingerprint: fp, name: nameDraft.trim().slice(0, 60), share: true },
    ]);
    if (ok) {
      setServerDraft("");
      setFpDraft("");
      setNameDraft("");
      setAdding(false);
    }
  };

  return (
    <Group title={t("server.extraTitle")} foot={t("server.extraHint")}>
      {relays.length === 0 && !adding && (
        <Row title={t("server.extraEmpty")}>
          <button className="ghost-btn small" onClick={() => setAdding(true)}>
            {t("server.extraAdd")}
          </button>
        </Row>
      )}
      {relays.map((r) => (
        <ToggleRow
          key={r.server}
          title={r.name || r.server}
          desc={
            <span style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
              {r.name && <span className="mono">{r.server}</span>}
              <button
                type="button"
                className="ghost-btn small"
                disabled={busy}
                aria-label={t("server.extraRemove")}
                onClick={() => void persist(relays.filter((x) => x.server !== r.server))}
              >
                <IconTrash size={14} />
                <span>{t("server.extraRemove")}</span>
              </button>
            </span>
          }
          checked={r.share}
          disabled={busy}
          onChange={(on) =>
            void persist(relays.map((x) => (x.server === r.server ? { ...x, share: on } : x)))
          }
        />
      ))}
      {relays.length > 0 && !adding && (
        <div className="row">
          <button className="ghost-btn small" disabled={busy} onClick={() => setAdding(true)}>
            {t("server.extraAdd")}
          </button>
        </div>
      )}
      {adding && (
        <div className="row stack" style={{ gap: 8 }}>
          <input
            type="text"
            placeholder={t("server.extraName")}
            value={nameDraft}
            onChange={(e) => setNameDraft(e.target.value)}
            disabled={busy}
          />
          <input
            type="text"
            placeholder="relay.example.com:4433"
            value={serverDraft}
            onChange={(e) => {
              setServerDraft(e.target.value);
              setError(null);
            }}
            disabled={busy}
          />
          <input
            type="text"
            placeholder={t("server.fingerprint")}
            value={fpDraft}
            onChange={(e) => {
              setFpDraft(e.target.value);
              setError(null);
            }}
            disabled={busy}
          />
          <div style={{ display: "flex", gap: 8 }}>
            <button type="button" className="primary-btn small" disabled={busy} onClick={() => void add()}>
              {t("server.save")}
            </button>
            <button
              type="button"
              className="ghost-btn small"
              disabled={busy}
              onClick={() => {
                setAdding(false);
                setError(null);
              }}
            >
              {t("confirm.cancel")}
            </button>
          </div>
        </div>
      )}
      {error && (
        <div className="row">
          <span className="field-error">{error}</span>
        </div>
      )}
    </Group>
  );
}

/**
 * 改服务器地址和证书指纹（桌面版）。规则和 Rust 的一样（见 server-config.ts），填得不对时就在输入框下面说明、不让保存。
 * 保存后 Rust 写进 config.toml，本机的被控端和主窗口马上换过去；`changed`：设置变了（和控制端服务的连接会断开一下）
 */
function ServerForm({ onCancel, onSaved }: { onCancel: () => void; onSaved: (cfg: ServerConfig, changed: boolean) => void }) {
  const t = useT();
  const settings = api.serverSettings!;
  const [cfg, setCfg] = useState<ServerConfig | null>(null);
  const [address, setAddress] = useState("");
  const [fingerprint, setFingerprint] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<Problem | null>(null);
  const addressId = useId();
  const fpId = useId();

  useEffect(() => {
    let live = true;
    settings.get().then(
      (c) => {
        if (!live) return;
        setCfg(c);
        setAddress(c.server);
        setFingerprint(c.fingerprint);
      },
      (e) => live && setError(toProblem(e)),
    );
    return () => {
      live = false;
    };
  }, [settings]);

  if (!cfg) {
    return error ? (
      <div className="alert bad" role="alert">
        <IconWarn size={16} />
        <span className="alert-text">{problemText(error)}</span>
      </div>
    ) : (
      <div className="loading">
        <span className="spinner tiny" />
      </div>
    );
  }

  const addressOk = validServer(address);
  const fp = normalizeFingerprint(fingerprint);
  const changed = address.trim() !== cfg.server || fp !== cfg.fingerprint;
  const isDefault = address.trim() === cfg.defaultServer && fp === cfg.defaultFingerprint;
  // 没有固定指纹、还是这个服务器时，给看第一次连接时记住的证书（可以和服务器日志对一下，一键固定）
  const remembered = !fp && address.trim() === cfg.server ? cfg.remembered : null;
  const canSave = addressOk && fp !== null && changed && !busy;

  const save = async () => {
    if (!canSave || fp === null) return;
    setBusy(true);
    setError(null);
    try {
      const next = await settings.set(address.trim(), fp);
      onSaved(next, next.server !== cfg.server || next.fingerprint !== cfg.fingerprint);
    } catch (e) {
      setError(toProblem(e));
      setBusy(false);
    }
  };

  return (
    <form
      className="form"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <div className="field">
        <label className="field-label" htmlFor={addressId}>
          {t("server.address")}
        </label>
        <input
          id={addressId}
          className={`text-input mono ${address.trim() && !addressOk ? "invalid" : ""}`}
          value={address}
          placeholder={cfg.defaultServer}
          spellCheck={false}
          autoComplete="off"
          autoCapitalize="off"
          autoFocus
          disabled={busy}
          onChange={(e) => setAddress(e.target.value)}
        />
        {address.trim() && !addressOk && <div className="field-error">{t("server.invalidAddress")}</div>}
      </div>

      <div className="field">
        <label className="field-label" htmlFor={fpId}>
          <span>
            {t("server.fingerprint")} <span className="field-optional">{t("server.optional")}</span>
          </span>
        </label>
        <textarea
          id={fpId}
          className={`text-input mono ${fp === null ? "invalid" : ""}`}
          rows={2}
          value={fingerprint}
          placeholder={t("server.fingerprintPlaceholder")}
          spellCheck={false}
          autoComplete="off"
          autoCapitalize="off"
          disabled={busy}
          onChange={(e) => setFingerprint(e.target.value)}
          // 指纹里没有换行：回车和地址栏一样是保存
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && e.nativeEvent.keyCode !== 229) {
              e.preventDefault();
              void save();
            }
          }}
        />
        {fp === null ? (
          <div className="field-error">{t("server.invalidFingerprint")}</div>
        ) : (
          <div className="field-hint">{t(fp ? "server.pinnedHint" : "server.unpinnedEditHint")}</div>
        )}
        {remembered && (
          <div className="remembered">
            <div className="remembered-head">
              <span>{t("server.remembered")}</span>
              <button type="button" className="text-btn" disabled={busy} onClick={() => setFingerprint(remembered)}>
                {t("server.pinRemembered")}
              </button>
            </div>
            <div className="mono">{remembered}</div>
          </div>
        )}
      </div>

      <div className="field-hint">{t("server.applyHint")}</div>

      {error && (
        <div className="alert bad" role="alert">
          <IconWarn size={16} />
          <span className="alert-text">{problemText(error)}</span>
        </div>
      )}

      <div className="form-actions">
        {!isDefault && (
          <button
            type="button"
            className="text-btn"
            title={t("server.useDefaultHint")}
            disabled={busy}
            onClick={() => {
              setAddress(cfg.defaultServer);
              setFingerprint(cfg.defaultFingerprint);
            }}
          >
            {t("server.useDefault")}
          </button>
        )}
        <span className="spacer" />
        <button type="button" className="ghost-btn" disabled={busy} onClick={onCancel}>
          {t("confirm.cancel")}
        </button>
        <button type="submit" className="primary-btn" disabled={!canSave}>
          {busy && <span className="spinner tiny" />}
          {t("server.save")}
        </button>
      </div>
    </form>
  );
}

// ───────────────────────── 更新 ─────────────────────────

const CHANNELS: UpdateChannel[] = ["stable", "prerelease"];
const GH_PROXY = "https://gh-proxy.org/";

/** 自定义前缀保存后才生效。选中的按钮始终反映实际使用的来源，校验和规范化由 Rust 做。 */
function UpdateProxy({ value, disabled }: { value: string; disabled: boolean }) {
  const t = useT();
  const id = useId();
  const input = useRef<HTMLInputElement>(null);
  const custom = value !== "" && value !== GH_PROXY;
  const [editing, setEditing] = useState(false);
  const [invalid, setInvalid] = useState(false);
  const [saving, setSaving] = useState(false);
  const busy = disabled || saving;
  useEffect(() => {
    if (invalid) input.current?.focus();
  }, [invalid]);

  async function save(prefix: string) {
    setSaving(true);
    try {
      await api.updates!.setProxy(prefix);
      setEditing(false);
      setInvalid(false);
    } catch {
      setInvalid(true);
    } finally {
      setSaving(false);
    }
  }
  return (
    <Group foot={t("update.proxyHint")}>
      <Row title={t("update.proxy")} desc={value || undefined}>
        <div className="segmented wrap" role="group" aria-label={t("update.proxy")}>
          {["", GH_PROXY].map((prefix) => (
            <button key={prefix} type="button" disabled={busy} className={value === prefix ? "active" : ""}
              aria-pressed={value === prefix} onClick={() => void save(prefix)}>
              {prefix ? "GH-Proxy" : t("update.direct")}
            </button>
          ))}
          <button type="button" disabled={busy} className={custom ? "active" : ""} aria-pressed={custom}
            aria-expanded={editing} aria-controls={editing ? `${id}-form` : undefined}
            onClick={() => { setEditing(!editing); setInvalid(false); }}>
            {t("update.custom")}
          </button>
        </div>
      </Row>
      {editing && (
        <form id={`${id}-form`} className="row stack" aria-label={t("update.proxy")} onSubmit={(e) => {
          e.preventDefault();
          if (!busy && input.current?.value.trim()) void save(input.current.value.trim());
        }}>
          <div className="field">
            <label className="field-label" htmlFor={id}>{t("update.prefix")}</label>
            <div id={`${id}-hint`} className="field-hint">{t("update.prefixHint")}</div>
            <input ref={input} id={id} name="updateProxy" type="url" required maxLength={512} autoFocus
              className={`text-input mono ${invalid ? "invalid" : ""}`} defaultValue={custom ? value : ""}
              placeholder="https://proxy.example.com/" autoComplete="off" autoCapitalize="off" spellCheck={false}
              disabled={busy} aria-invalid={invalid} aria-describedby={invalid ? `${id}-error` : `${id}-hint`}
              onChange={() => setInvalid(false)} />
            {invalid && <div id={`${id}-error`} role="alert" className="field-error">{t("update.invalidProxy")}</div>}
          </div>
          <div className="form-actions">
            <button type="button" className="ghost-btn" onClick={() => setEditing(false)}>{t("confirm.cancel")}</button>
            <button type="submit" className="primary-btn" disabled={busy}>{t("server.save")}</button>
          </div>
        </form>
      )}
    </Group>
  );
}

/**
 * 自动更新（桌面版，有更新源的构建才有）：现在怎么样、一个按钮（检查 / 更新 / 重试）、更新通道、自动检查。
 * 检查、下载、安装都在 Rust 里，这里只显示和转达
 */
function UpdatesPage({ u }: { u: UpdateStatus }) {
  const t = useT();
  const updates = api.updates!;
  const release = "release" in u ? u.release : null;
  const pct = u.state === "downloading" && u.total > 0 ? Math.min(100, Math.floor((u.received * 100) / u.total)) : 0;
  const showRestartHint = u.canInstall && (u.state === "available" || (u.state === "failed" && release));
  const installing = u.state === "downloading" || u.state === "installing";
  return (
    <>
      <h1 className="page-title">{t("settings.updates")}</h1>
      <Group>
        <div className="row stack">
          <div className="update-head">
            <div className="row-text">
              <div className={`update-state ${u.state}`} role={u.state === "failed" ? "alert" : undefined}>
                {updateStateText(u)}
                {release?.prerelease && <span className="badge warn">{t("update.prereleaseBadge")}</span>}
              </div>
              <div className="row-desc">{t("about.desktop", { version: u.current })}</div>
            </div>
            <UpdateButton u={u} />
          </div>
          {u.state === "downloading" && (
            <div className="progress" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
              <div style={{ width: `${pct}%` }} />
            </div>
          )}
          {release && (
            <button className="text-btn left" onClick={() => void updates.openPage()}>
              {t("update.notes")}
            </button>
          )}
          {showRestartHint && <div className="row-desc">{t("update.restartHint")}</div>}
          {!u.canInstall && release && <div className="row-desc">{t("update.manualHint")}</div>}
        </div>
      </Group>
      <Group title={t("update.channel")} foot={t(`update.channelHint.${u.channel}` as const)}>
        <Row title={t("update.channel")}>
          <div className="segmented" role="group" aria-label={t("update.channel")}>
            {CHANNELS.map((c) => (
              <button
                key={c}
                className={u.channel === c ? "active" : ""}
                disabled={installing}
                aria-pressed={u.channel === c}
                onClick={() => void updates.setChannel(c)}
              >
                {t(`update.channel.${c}` as const)}
              </button>
            ))}
          </div>
        </Row>
        <ToggleRow
          title={t("update.auto")}
          desc={t("update.autoHint")}
          checked={u.autoCheck}
          onChange={(on) => void updates.setAutoCheck(on)}
        />
      </Group>
      {u.proxy != null && <UpdateProxy value={u.proxy} disabled={installing} />}
    </>
  );
}

/** 更新现在怎么样了 */
function updateStateText(u: UpdateStatus): string {
  switch (u.state) {
    case "idle":
      return t("update.idle");
    case "checking":
      return t("update.checking");
    case "upToDate":
      return t("update.upToDate");
    case "available":
      return t("update.available", { version: u.release.version });
    case "downloading": {
      const pct = u.total > 0 ? Math.min(100, Math.floor((u.received * 100) / u.total)) : 0;
      return t("update.downloading", { version: u.release.version, pct });
    }
    case "installing":
      return t("update.installing", { version: u.release.version });
    case "failed": {
      const reason = updateProblemText(u.problem);
      return u.release
        ? t("update.failedInstall", { version: u.release.version, reason })
        : t("update.failedCheck", { reason });
    }
  }
}

/** 找到了新版本是"更新"（不能自己装时是"去下载"），没能更新是"重试"，其它时候是"检查更新" */
function UpdateButton({ u }: { u: UpdateStatus }) {
  const t = useT();
  const updates = api.updates;
  if (!updates || u.state === "downloading" || u.state === "installing") return null;
  const release = "release" in u ? u.release : null;
  const manual = !u.canInstall || (u.state === "failed" && u.problem.kind === "noPermission");
  if (release) {
    const label = manual ? t("update.download") : t(u.state === "failed" ? "update.retry" : "update.install");
    return (
      <button className="primary-btn" onClick={() => void updates.install()}>
        <IconDownload size={15} />
        {label}
      </button>
    );
  }
  return (
    <button className="ghost-btn" disabled={u.state === "checking"} onClick={() => void updates.check()}>
      <IconRefresh size={14} className={u.state === "checking" ? "spin" : undefined} />
      <span>{t("update.check")}</span>
    </button>
  );
}

// ───────────────────────── 关于 ─────────────────────────

function AboutPage() {
  const t = useT();
  const app = useStore((s) => s.app);
  const host = useStore((s) => s.host);
  const web = api.kind === "web";
  return (
    <>
      <h1 className="page-title">{t("settings.about")}</h1>
      <div className="about-head">
        <Logo size={52} />
        <div>
          <div className="about-name">Airhand</div>
          <div className="row-desc">{t("about.tagline")}</div>
          <div className="row-desc">{t(web ? "about.web" : "about.desktop", { version: app?.version ?? "—" })}</div>
        </div>
      </div>

      {/* 设置、本机的控制码、我的设备都在这个文件里 */}
      {app?.configPath && (
        <Group title={t("menu.config")} foot={t("menu.configHint")}>
          <div className="row">
            <div className="row-text">
              <div className="path">{breakablePath(app.configPath)}</div>
            </div>
            <div className="row-control">
              <CopyButton text={app.configPath} />
            </div>
          </div>
        </Group>
      )}

      {/* 网页版：浏览器会拦下这些快捷键 */}
      {!web && (
        <Group title={t("menu.shortcuts")} foot={t("menu.shortcutsHint")}>
          <div className="row">
            <div className="keys-grid">
              <Keys keys={["Ctrl", "T"]}>{t("shortcut.newTab")}</Keys>
              <Keys keys={["Ctrl", "W"]}>{t("shortcut.closeTab")}</Keys>
              <Keys keys={["Ctrl", "Tab"]}>{t("shortcut.nextTab")}</Keys>
              <Keys keys={["Ctrl", "1~9"]}>{t("shortcut.nthTab")}</Keys>
              <Keys keys={["Ctrl", "Shift", "T"]}>{t("shortcut.reopen")}</Keys>
              <Keys keys={["Ctrl", ","]}>{t("shortcut.settings")}</Keys>
            </div>
          </div>
        </Group>
      )}

      {!web && api.host && (
        <Group>
          {host?.canUninstall && (
            <Row
              title={
                <span className="row-title-icon">
                  <IconTrash size={15} />
                  {t("about.uninstall")}
                </span>
              }
              desc={t("about.uninstallHint")}
            >
              <button className="ghost-btn small" onClick={() => hostAction({ cmd: "uninstall" })}>
                {t("about.uninstall")}
              </button>
            </Row>
          )}
          <Row
            title={
              <span className="row-title-icon">
                <IconLogOut size={15} />
                {t("about.quit")}
              </span>
            }
            desc={t("about.quitHint")}
          >
            <button className="danger-ghost small" onClick={() => store.setConfirm({ kind: "quit" })}>
              {t("about.quit")}
            </button>
          </Row>
        </Group>
      )}
    </>
  );
}

/** 长路径只在分隔符后面换行，不把文件名从中间断开 */
function breakablePath(path: string): ReactNode[] {
  return path.split(/(?<=[\\/])/).map((part, i) => (
    <span key={i}>
      {part}
      <wbr />
    </span>
  ));
}

function Keys({ keys, children }: { keys: string[]; children: ReactNode }) {
  return (
    <>
      <span className="keys">
        {keys.map((k) => (
          <kbd key={k}>{k}</kbd>
        ))}
      </span>
      <span>{children}</span>
    </>
  );
}
