import { useEffect, useState } from "react";
import { fmtCode, openSession } from "../lib/actions";
import { api, type HostState, type SavedDevice } from "../lib/api";
import { bestCodec } from "../lib/codec";
import { deviceTitle } from "../lib/devices";
import { sortDevicesWithPins } from "../lib/home-prefs";
import { useT } from "../lib/i18n";
import { presetSettings } from "../lib/presets";
import { controlledBy, isDesktop, store, useStore, type HomeSection } from "../lib/store";
import { DeviceOsIcon } from "./DeviceCover";
import { IconAssist, IconCheck, IconCopy, IconGrid, IconPin, IconSettings } from "./Icons";

function hostHasAlerts(h: HostState | null): boolean {
  if (!h?.available) return false;
  return h.runtime === "stopped" || !!h.permissions || h.windowsToGo;
}

export function HomeSidebar({
  effectiveSection,
  activeCode,
  showHost,
  mobileOpen,
  onCloseMobile,
}: {
  effectiveSection: Exclude<HomeSection, "auto">;
  activeCode: string | null;
  showHost: boolean;
  mobileOpen: boolean;
  onCloseMobile: () => void;
}) {
  const t = useT();
  const devices = useStore((s) => s.devices);
  const pinnedCodes = useStore((s) => s.pinnedCodes);
  const devicePresence = useStore((s) => s.devicePresence);
  const sessions = useStore((s) => s.sessions);
  const host = useStore((s) => s.host);
  const controlled = useStore(controlledBy);
  const update = useStore((s) => s.update);
  const draft = useStore((s) => s.draft);
  const decoders = useStore((s) => s.decoders);
  const online = useStore((s) => s.server.state === "connected");
  const web = api.kind === "web";

  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const id = window.setTimeout(() => setCopied(false), 1800);
    return () => clearTimeout(id);
  }, [copied]);

  const sorted = sortDevicesWithPins(devices, pinnedCodes);
  const pinSet = new Set(pinnedCodes);
  const liveCodes = new Set(sessions.filter(isDesktop).map((s) => s.code));
  const codec = bestCodec(decoders);
  const hasAlert = hostHasAlerts(host);
  const hostRunning = host?.runtime === "running" && !!host.code;

  const openDeviceDetail = (d: SavedDevice) => {
    store.selectHomeDevice(d.code);
    onCloseMobile();
  };

  const quickConnect = (d: SavedDevice) => {
    if (draft.busy || !online || devicePresence[d.code] === false) return;
    if (!d.quality && !codec) return;
    void openSession(d.code, d.quality ?? presetSettings(draft.preset, codec!), { mode: "desktop" });
    onCloseMobile();
  };

  const copyHostCode = async () => {
    if (!host?.code) return;
    try {
      await navigator.clipboard.writeText(host.code);
      setCopied(true);
    } catch {
      // 忽略剪贴板权限拒绝，用户可点进本机页手动复制
    }
  };

  return (
    <aside className={`home-sidebar ${mobileOpen ? "open" : ""}`} aria-label={t("devices.title")}>
      <div className="sidebar-scroll">
        <div className="sidebar-group">
          <div className="sidebar-group-title">{t(web ? "devices.recent" : "devices.title")}</div>
          <button
            type="button"
            className={`sidebar-item ${effectiveSection === "grid" ? "active" : ""}`}
            onClick={() => {
              store.setHomeSection("grid");
              onCloseMobile();
            }}
          >
            <span className="sidebar-item-main">
              <IconGrid size={16} />
              <span className="ellipsis">{t("home.allDevices")}</span>
            </span>
            <span className="sidebar-count">{devices.length}</span>
          </button>

          {sorted.length > 0 && (
            <ul className="sidebar-devices" role="list">
              {sorted.map((d) => {
                const active = effectiveSection === "detail" && activeCode === d.code;
                const live = liveCodes.has(d.code);
                const pinned = pinSet.has(d.code);
                const presence = devicePresence[d.code];
                const isOffline = !live && presence === false;
                return (
                  <li key={d.code}>
                    <button
                      type="button"
                      className={`sidebar-item ${active ? "active" : ""} ${isOffline ? "is-offline" : ""}`}
                      title={`${deviceTitle(d)} · ${fmtCode(d.code)}${presence !== undefined ? ` · ${t(presence ? "devices.online" : "devices.offline")}` : ""}`}
                      onClick={() => openDeviceDetail(d)}
                      onDoubleClick={() => quickConnect(d)}
                    >
                      <span className="sidebar-item-main">
                        <DeviceOsIcon os={d.os} size={15} />
                        <span className="ellipsis">{deviceTitle(d)}</span>
                      </span>
                      <span className="sidebar-item-end">
                        {live ? (
                          <span className="dot live" aria-label={t("devices.open")} />
                        ) : presence !== undefined ? (
                          <span
                            className={`dot ${presence ? "online" : "offline"}`}
                            title={t(presence ? "devices.online" : "devices.offline")}
                          />
                        ) : null}
                        {pinned && <IconPin size={12} className="sidebar-pin" />}
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </div>

        <div className="sidebar-group">
          <div className="sidebar-group-title">{t("home.remoteAssist")}</div>
          <button
            type="button"
            className={`sidebar-item ${effectiveSection === "assist" ? "active" : ""}`}
            onClick={() => {
              store.setHomeSection("assist");
              onCloseMobile();
            }}
          >
            <span className="sidebar-item-main">
              <IconAssist size={16} />
              <span className="ellipsis">{t(showHost ? "home.connectAndHost" : "home.connectNew")}</span>
            </span>
            {controlled > 0 ? (
              <span className="sidebar-badge live">
                <span className="dot live-ring" />
                {t("home.controlledBadge")}
              </span>
            ) : hostRunning && (host?.terminals.length ?? 0) > 0 ? (
              <span className="sidebar-badge">{host!.terminals.length}</span>
            ) : hasAlert ? (
              <span className="dot warn" />
            ) : null}
          </button>
        </div>
      </div>

      <div className="sidebar-footer">
        {showHost && (
          <div className="sidebar-host-bar">
            <button
              type="button"
              className="sidebar-host-jump"
              onClick={() => {
                store.setHomeSection("assist");
                onCloseMobile();
              }}
            >
              <span className="sidebar-host-label">
                <span className={`dot ${hostRunning ? "good" : hasAlert ? "warn" : "muted"}`} />
                <span>{t("home.hostCodeShort")}</span>
              </span>
              <span className="sidebar-host-code">{host?.code ? fmtCode(host.code) : "––– –––"}</span>
            </button>
            <button
              type="button"
              className="icon-btn sidebar-host-copy"
              disabled={!host?.code}
              title={t("host.copyCode")}
              aria-label={t("host.copyCode")}
              onClick={() => void copyHostCode()}
            >
              {copied ? <IconCheck size={15} /> : <IconCopy size={15} />}
            </button>
          </div>
        )}

        <button
          type="button"
          className="sidebar-item sidebar-settings"
          onClick={() => {
            store.openSettings();
            onCloseMobile();
          }}
        >
          <span className="sidebar-item-main">
            <IconSettings size={16} />
            <span>{t("settings.title")}</span>
          </span>
          {update?.enabled && update.state === "available" && <span className="dot live" />}
        </button>
      </div>
    </aside>
  );
}
