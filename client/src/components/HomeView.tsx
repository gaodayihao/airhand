// 桌面端：左侧固定导航栏（我的设备 / 全部设备 / 远程协助 & 本机码条）+ 右侧主舞台。
import { lazy, Suspense, useEffect, useState } from "react";
import { api, type HostState } from "../lib/api";
import { fmtCode, hostAction } from "../lib/actions";
import { sortDevicesWithPins } from "../lib/home-prefs";
import { useT, type MsgKey } from "../lib/i18n";
import { problemText } from "../lib/messages";
import { store, useStore, type HomeSection } from "../lib/store";
import { ConnectCard } from "./ConnectCard";
import { DeviceDetailView } from "./DeviceDetailView";
import { DeviceList } from "./DeviceList";
import { HomeSidebar } from "./HomeSidebar";
import { IconCheck, IconCopy, IconInfo, IconMenu, IconMonitor, IconRefresh, IconShieldCheck, IconTerminal, IconWarn } from "./Icons";
import { PairingCode } from "./PairingCode";

const LocalTerminals = lazy(() => import("./LocalTerminals"));

export function HomeView() {
  const t = useT();
  const host = useStore((s) => s.host);
  const devices = useStore((s) => s.devices);
  const pinnedCodes = useStore((s) => s.pinnedCodes);
  const homeSection = useStore((s) => s.homeSection);
  const selectedCode = useStore((s) => s.selectedDeviceCode);
  const [mobileNavOpen, setMobileNavOpen] = useState(false);

  const showHost = !!api.host && (host === null || host.available);
  const sorted = sortDevicesWithPins(devices, pinnedCodes);
  const resolvedDevice =
    (selectedCode ? sorted.find((d) => d.code === selectedCode) : undefined) ?? sorted[0] ?? null;

  let effectiveSection: Exclude<HomeSection, "auto">;
  if (homeSection === "auto") {
    effectiveSection = resolvedDevice ? "detail" : "assist";
  } else if (homeSection === "detail" && !resolvedDevice) {
    effectiveSection = "assist";
  } else {
    effectiveSection = homeSection;
  }

  return (
    <div className="home">
      <div className="home-shell">
        <div className="home-mobile-bar">
          <button
            type="button"
            className="ghost-btn small"
            aria-expanded={mobileNavOpen}
            aria-label={t("home.sidebarToggle")}
            onClick={() => setMobileNavOpen((v) => !v)}
          >
            <IconMenu size={16} />
            <span>{t("devices.title")}</span>
          </button>
          <button
            type="button"
            className="primary-btn small"
            onClick={() => {
              store.setHomeSection("assist");
              setMobileNavOpen(false);
            }}
          >
            {t("home.connectNew")}
          </button>
        </div>

        <HomeSidebar
          effectiveSection={effectiveSection}
          activeCode={resolvedDevice?.code ?? null}
          showHost={showHost}
          mobileOpen={mobileNavOpen}
          onCloseMobile={() => setMobileNavOpen(false)}
        />

        <div className="home-stage">
          {effectiveSection === "detail" && resolvedDevice ? (
            <DeviceDetailView device={resolvedDevice} />
          ) : effectiveSection === "grid" ? (
            <DeviceList />
          ) : (
            <div className="assist-stack">
              <header className="assist-head">
                <h1 className="assist-title">{t(showHost ? "assist.title" : "connect.title")}</h1>
                <p className="assist-sub">{t(showHost ? "assist.subtitle" : "assist.subtitleWeb")}</p>
              </header>
              {showHost && <ThisDevice host={host} />}
              <ConnectCard />
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

type Tone = "good" | "warn" | "bad" | "muted";

function hostStatus(h: HostState | null): { tone: Tone; label: MsgKey } {
  if (!h) return { tone: "muted", label: "host.status.starting" };
  if (h.runtime === "stopped") return { tone: "bad", label: "host.status.stopped" };
  if (h.runtime === "starting") return { tone: "warn", label: "host.status.starting" };
  if (h.runtime === "elsewhere") return { tone: "muted", label: "host.status.elsewhere" };
  if (h.server.state === "connected" && h.code) return { tone: "good", label: "host.status.online" };
  if (h.server.state === "disconnected") return { tone: "bad", label: "host.status.offline" };
  return { tone: "warn", label: "host.status.connecting" };
}

function ThisDevice({ host }: { host: HostState | null }) {
  const t = useT();
  const name = useStore((s) => s.app?.hostname);
  const status = hostStatus(host);
  const running = host?.runtime === "running";
  const [viewing, setViewing] = useState(false);
  const count = host?.terminals.length ?? 0;
  useEffect(() => {
    if (!count) setViewing(false);
  }, [count]);
  return (
    <section className="card host-card" aria-labelledby="host-title">
      <header className="card-head">
        <div className="host-head-left">
          <h2 id="host-title" className="card-title"><IconMonitor size={21} />{t("host.title")}</h2>
          {name && <span className="host-name ellipsis" title={name}>{name}</span>}
          {running && host.viewOnly != null && (
            <button className="text-btn" onClick={() => store.openSettings("host")}>
              {t(host.viewOnly ? "host.accessView" : "host.accessControl")}
            </button>
          )}
        </div>
        <span className={`status-pill ${status.tone}`}><span className="dot" />{t(status.label)}</span>
      </header>
      {running && host.controllers.length > 0 && <Controllers host={host} />}
      {running && count > 0 && (
        <>
          <button className="ghost-btn small" onClick={() => setViewing(true)}>
            <IconTerminal size={17} />{t("terminal.viewLocal", { n: count })}
          </button>
          {viewing && (
            <Suspense fallback={<span className="spinner tiny" />}>
              <LocalTerminals terminals={host.terminals} onClose={() => setViewing(false)} />
            </Suspense>
          )}
        </>
      )}
      {host && <HostAlerts host={host} />}
      {running && <Codes host={host} />}
      {running && host.controllers.length === 0 && (
        <p className="card-foot"><IconShieldCheck size={17} />{t("host.share")}</p>
      )}
    </section>
  );
}

/** 要本机的用户处理的问题：服务没运行、在别的用户那里、macOS 没给权限、Windows To Go */
function HostAlerts({ host }: { host: HostState }) {
  const t = useT();
  return (
    <>
      {host.runtime === "stopped" && (
        <div className="alert bad" role="alert">
          <IconWarn size={16} />
          <span className="alert-text">{t("host.stopped")}</span>
          <button className="primary-btn small" onClick={() => hostAction({ cmd: "startService" })}>
            {t("host.startService")}
          </button>
        </div>
      )}
      {host.runtime === "starting" && (
        <div className="alert" role="status">
          <span className="spinner tiny" />
          <span className="alert-text">{t("host.starting")}</span>
        </div>
      )}
      {host.runtime === "elsewhere" && (
        <div className="alert" role="status">
          <IconInfo size={16} />
          <span className="alert-text">{t("host.elsewhere")}</span>
        </div>
      )}
      {host.permissions && (!host.viewOnly || host.permissions.screen) && (
        <div className="alert warn stack" role="alert">
          <div className="alert-title">
            <IconWarn size={16} />
            {t(host.viewOnly ? "host.perm.view" : "host.perm.title")}
          </div>
          {host.permissions.screen && (
            <div className="alert-row">
              <span>{t("host.perm.screen")}</span>
              <button className="ghost-btn small" onClick={() => hostAction({ cmd: "openPermission", pane: "screen" })}>
                {t("host.perm.open")}
              </button>
            </div>
          )}
          {host.permissions.input && !host.viewOnly && (
            <div className="alert-row">
              <span>{t("host.perm.input")}</span>
              <button className="ghost-btn small" onClick={() => hostAction({ cmd: "openPermission", pane: "input" })}>
                {t("host.perm.open")}
              </button>
            </div>
          )}
        </div>
      )}
      {host.windowsToGo && (
        <div className="alert warn">
          <IconWarn size={16} />
          <span className="alert-text">{t("host.windowsToGo")}</span>
        </div>
      )}
    </>
  );
}

function Codes({ host }: { host: HostState }) {
  const t = useT();
  const { code, pairing } = host;
  const [copied, setCopied] = useState<"code" | "pairing" | "failed" | null>(null);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(null), 1800);
    return () => clearTimeout(timer);
  }, [copied]);
  const copy = async (what: "code" | "pairing") => {
    const value = host[what];
    if (!value) return;
    try {
      await navigator.clipboard.writeText(value);
      setCopied(what);
    } catch {
      setCopied("failed");
    }
  };
  return (
    <div className="codes">
      <div className="code-main">
        <div className="code-label">
          <span>{t("host.code")}</span>
          <button className="icon-btn" title={t("host.newCode")} aria-label={t("host.newCode")} disabled={!code}
            onClick={() => store.setConfirm({ kind: "newCode" })}><IconRefresh size={16} /></button>
        </div>
        <button className="big-code" title={t("host.clickToCopy")} disabled={!code} onClick={() => copy("code")}>
          <span>{code ? fmtCode(code) : "––– –––"}</span>
          <span className="copy-action" aria-label={t("host.copyCode")}>
            {copied === "code" ? <IconCheck size={17} /> : <IconCopy size={17} />}
            {t(copied === "code" ? "common.copied" : "common.copy")}
          </span>
        </button>
        {!code && host.server.state === "disconnected" && <p className="field-error">{problemText(host.server.reason)}</p>}
      </div>
      {host.pairingLocked ? (
        <div className="alert warn" role="alert">
          <IconWarn size={16} />
          <span className="alert-text">{t("host.pairingLocked")}</span>
          <button className="ghost-btn small" onClick={() => hostAction({ cmd: "newPairing" })}>
            {t("host.pairingLockedAction")}
          </button>
        </div>
      ) : pairing && (
        <div className="pairing-row">
          <div className="code-label">
            <span>{t("host.pairing")}</span><span className="field-hint">{t("host.pairingHint")}</span>
          </div>
          <div className="pairing-actions">
            <PairingCode value={pairing} />
            <button className="icon-btn" title={t("host.copyPairing")} aria-label={t("host.copyPairing")} onClick={() => copy("pairing")}>
              {copied === "pairing" ? <IconCheck size={17} /> : <IconCopy size={17} />}
            </button>
            <button className="icon-btn" title={t("host.newPairing")} aria-label={t("host.newPairing")}
              onClick={() => hostAction({ cmd: "newPairing" })}><IconRefresh size={16} /></button>
          </div>
        </div>
      )}
      <ExtraRelaysHostSection host={host} />
      <LanSharingSection host={host} />
      <span role="status" className={copied === "failed" ? "field-error" : "visually-hidden"}>
        {copied && t(copied === "failed" ? "common.copyFailed" : "common.copied")}
      </span>
    </div>
  );
}

function ExtraRelaysHostSection({ host }: { host: HostState }) {
  const t = useT();
  const list = host.extraRelays ?? [];
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  useEffect(() => {
    if (!copiedKey) return;
    const timer = window.setTimeout(() => setCopiedKey(null), 1800);
    return () => clearTimeout(timer);
  }, [copiedKey]);
  if (list.length === 0) return null;

  return (
    <div className="pairing-row" style={{ flexDirection: "column", alignItems: "stretch", gap: 6 }}>
      <div className="code-label">
        <span>{t("host.extraRelaysTitle")}</span>
      </div>
      {list.map((r) => {
        const tone = r.state.state === "connected" ? "good" : r.state.state === "connecting" ? "warn" : "bad";
        const code = r.state.state === "connected" && r.code ? r.code : null;
        return (
          <div
            key={r.server}
            style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 6, minWidth: 0 }}>
              <span className={`dot ${tone}`} />
              <span className="ellipsis" title={r.server}>{r.name || r.server}</span>
            </div>
            {code ? (
              <button
                type="button"
                className="ghost-btn small"
                style={{ display: "flex", alignItems: "center", gap: 6, fontFamily: "var(--mono)" }}
                onClick={async () => {
                  try {
                    await navigator.clipboard.writeText(fmtCode(code));
                    setCopiedKey(r.server);
                  } catch {
                    // ignore
                  }
                }}
              >
                <span>{fmtCode(code)}</span>
                {copiedKey === r.server ? <IconCheck size={14} /> : <IconCopy size={14} />}
              </button>
            ) : (
              <span className="field-hint">
                {t(r.state.state === "disconnected" ? "server.short.offline" : `server.short.${r.state.state}`)}
              </span>
            )}
          </div>
        );
      })}
    </div>
  );
}

function LanSharingSection({ host }: { host: HostState }) {
  const t = useT();
  const enabled = !!host.lanEnabled;
  const port = host.lanPort ?? 4434;
  const addresses = host.lanAddresses ?? [];
  const [portDraft, setPortDraft] = useState(String(port));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copiedAddr, setCopiedAddr] = useState<string | null>(null);
  useEffect(() => {
    setPortDraft(String(port));
  }, [port]);
  useEffect(() => {
    if (!copiedAddr) return;
    const timer = window.setTimeout(() => setCopiedAddr(null), 1800);
    return () => clearTimeout(timer);
  }, [copiedAddr]);
  if (!api.setLanSharing) return null;

  const apply = async (nextEnabled: boolean, rawPort = portDraft) => {
    const parsed = Number(rawPort);
    if (!Number.isInteger(parsed) || parsed < 1 || parsed > 65535) {
      setError(t("host.lanPortInvalid"));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.setLanSharing!(nextEnabled, parsed);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="pairing-row" style={{ flexDirection: "column", alignItems: "stretch", gap: 8 }}>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
        <div className="code-label">
          <span>{t("host.lanTitle")}</span>
          <span className="field-hint">{t("host.lanHint")}</span>
        </div>
        <input
          type="checkbox"
          className="switch"
          checked={enabled}
          disabled={busy}
          aria-label={t("host.lanTitle")}
          onChange={(e) => void apply(e.target.checked)}
        />
      </div>
      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
        <label className="field-hint" htmlFor="host-lan-port">{t("host.lanPort")}</label>
        <input
          id="host-lan-port"
          type="number"
          min={1}
          max={65535}
          value={portDraft}
          disabled={busy}
          style={{ width: 92 }}
          onChange={(e) => setPortDraft(e.target.value)}
        />
        {Number(portDraft) !== port && (
          <button type="button" className="ghost-btn small" disabled={busy} onClick={() => void apply(enabled)}>
            {t("host.lanApply")}
          </button>
        )}
      </div>
      {enabled && (
        addresses.length > 0 ? (
          <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
            {addresses.map((addr) => (
              <button
                key={addr}
                type="button"
                className="ghost-btn small"
                style={{ display: "flex", justifyContent: "space-between", fontFamily: "var(--mono)" }}
                onClick={async () => {
                  try {
                    await navigator.clipboard.writeText(addr);
                    setCopiedAddr(addr);
                  } catch {
                    // ignore
                  }
                }}
              >
                <span>{addr}</span>
                {copiedAddr === addr ? <IconCheck size={15} /> : <IconCopy size={15} />}
              </button>
            ))}
          </div>
        ) : (
          <span className="field-hint">{t("host.lanNoAddresses")}</span>
        )
      )}
      {error && <span className="field-error">{error}</span>}
    </div>
  );
}

/** 控制者和断开操作始终放在本机控制码上方，避免被长权限提示挤到屏幕外。 */
function Controllers({ host }: { host: HostState }) {
  const t = useT();
  const list = host.controllers;
  return (
    <div className="controllers" role="status">
      <div className="controllers-head">
        <span className="dot live-ring" />
        <span className="controllers-title">{t("host.controlledBy", { n: list.length })}</span>
        <button className="danger-ghost small" onClick={() => hostAction({ cmd: "kickAll" })}>
          {t("host.kickAll")}
        </button>
      </div>
      <ul className="controller-list">
        {list.map((c) => (
          <li key={c.id} className="controller">
            <span className="avatar small">{(c.name || "?").slice(0, 1).toUpperCase()}</span>
            <span className="controller-meta">
              <span className="controller-name">
                <span className="ellipsis">{c.name || t("host.unknownDevice")}</span>
                {c.terminal && <span className="badge">{t("host.viaTerminal")}</span>}
                {c.application && <span className="badge">{t("connect.application")}</span>}
                {c.extension && <span className="badge">{t("connect.extension")}</span>}
                {c.viewOnly && <span className="badge">{t("connect.viewOnly")}</span>}
              </span>
              <span className="controller-sub">
                {c.ip}
                {c.safety && (
                  <span title={t("host.safetyHint")}>
                    {" · "}
                    {t("host.safety", { code: c.safety })}
                  </span>
                )}
              </span>
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
