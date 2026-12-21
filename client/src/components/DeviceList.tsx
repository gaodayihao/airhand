import { useEffect, useRef, useState } from "react";
import { forgetDevice, openFiles, openSession, openTerminal, restoreDevice } from "../lib/actions";
import { api, type SavedDevice } from "../lib/api";
import { bestCodec } from "../lib/codec";
import { deviceTitle, fmtCode, matchDevice, relativeTime } from "../lib/devices";
import { deviceOsKind, sortDevicesWithPins, type DeviceOsKind } from "../lib/home-prefs";
import { getLang, useT } from "../lib/i18n";
import { sessionStateText } from "../lib/messages";
import { presetSettings } from "../lib/presets";
import type { RemoteSession } from "../lib/session";
import { isDesktop, store, useSession, useStore } from "../lib/store";
import devicesIllustration from "./devices.svg";
import { DeviceCover, DeviceOsIcon } from "./DeviceCover";
import { IconFolder, IconHistory, IconPin, IconPlay, IconPlus, IconSearch, IconTerminal, IconTrash } from "./Icons";

type OsFilter = "all" | DeviceOsKind;

const OS_FILTER_LABELS: { id: OsFilter; label?: string }[] = [
  { id: "all" },
  { id: "windows", label: "Windows" },
  { id: "macos", label: "macOS" },
  { id: "android", label: "Android" },
  { id: "linux", label: "Linux" },
];

/** 全部设备网格视图（侧栏点击“全部设备”进入）。 */
export function DeviceList() {
  const t = useT();
  const devices = useStore((s) => s.devices);
  const pinnedCodes = useStore((s) => s.pinnedCodes);
  const deviceThumbs = useStore((s) => s.deviceThumbs);
  const devicePresence = useStore((s) => s.devicePresence);
  const saved = useStore((s) => s.devicesSaved);
  const sessions = useStore((s) => s.sessions);
  const disabled = useStore((s) => s.draft.busy || s.server.state !== "connected");
  const preset = useStore((s) => s.draft.preset);
  const codec = bestCodec(useStore((s) => s.decoders));

  const [query, setQuery] = useState("");
  const [osFilter, setOsFilter] = useState<OsFilter>("all");
  const [removed, setRemoved] = useState<SavedDevice | null>(null);
  const search = useRef<HTMLInputElement>(null);
  const web = api.kind === "web";

  useEffect(() => {
    if (!removed) return;
    const timer = window.setTimeout(() => setRemoved(null), 6000);
    return () => clearTimeout(timer);
  }, [removed]);

  const sorted = sortDevicesWithPins(devices, pinnedCodes);
  const pinSet = new Set(pinnedCodes);
  const open = new Map(sessions.filter(isDesktop).filter((s) => s.mode === "desktop").map((s) => [s.code, s]));
  const presentKinds = new Set(devices.map((d) => deviceOsKind(d.os)));
  const filters = OS_FILTER_LABELS.filter(
    (f) => f.id === "all" || f.id === "windows" || f.id === "macos" || f.id === "android" || presentKinds.has(f.id),
  );
  const shown = sorted.filter((d) => {
    const matchOs = osFilter === "all" || deviceOsKind(d.os) === osFilter;
    return matchOs && matchDevice(d, query);
  });

  return (
    <section className="devices-grid-page" aria-labelledby="devices-title">
      <header className="grid-page-head">
        <div>
          <h1 id="devices-title" className="grid-page-title">
            {t(web ? "devices.recent" : "home.allDevices")}
          </h1>
          <p className="grid-page-sub">{t("devices.countSummary", { n: devices.length })}</p>
        </div>
        <button type="button" className="primary-btn" onClick={() => store.setHomeSection("assist")}>
          <IconPlus size={15} />
          <span>{t("home.connectNew")}</span>
        </button>
      </header>

      {(devices.length > 0 || query) && (
        <div className="grid-toolbar">
          <div className="os-filters" role="group" aria-label={t("devices.title")}>
            {filters.map((f) => (
              <button
                key={f.id}
                type="button"
                className={`os-filter-btn ${osFilter === f.id ? "active" : ""}`}
                onClick={() => setOsFilter(f.id)}
              >
                {f.label ?? t("devices.filterAll")}
              </button>
            ))}
          </div>
          <search className="device-search">
            <IconSearch size={16} />
            <input
              type="search"
              name="devices"
              ref={search}
              value={query}
              autoComplete="off"
              spellCheck={false}
              placeholder={t("devices.search")}
              aria-label={t("devices.search")}
              onChange={(e) => setQuery(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape" && !e.nativeEvent.isComposing) setQuery("");
              }}
            />
          </search>
        </div>
      )}

      {removed && (
        <div className="undo-bar" role="status">
          <span className="ellipsis">{t("devices.removed", { name: deviceTitle(removed) })}</span>
          <button
            type="button"
            className="text-btn"
            onClick={() => {
              restoreDevice(removed);
              setRemoved(null);
            }}
          >
            {t("devices.undo")}
          </button>
        </div>
      )}

      {shown.length > 0 ? (
        <ul className="device-cards-grid" role="list">
          {shown.map((d) => (
            <DeviceCard
              key={d.code}
              device={d}
              thumb={deviceThumbs[d.code]}
              pinned={pinSet.has(d.code)}
              presence={devicePresence[d.code]}
              session={open.get(d.code)}
              disabled={disabled}
              onSelect={() => store.selectHomeDevice(d.code)}
              onOpen={() => {
                const existing = open.get(d.code);
                if (existing) {
                  store.setView(existing.id);
                  if (existing.state === "closed") existing.reconnect();
                  return;
                }
                if (codec) void openSession(d.code, d.quality ?? presetSettings(preset, codec), { mode: "desktop" });
              }}
              onForget={() => {
                forgetDevice(d.code);
                setRemoved(d);
              }}
            />
          ))}
        </ul>
      ) : query || osFilter !== "all" ? (
        <div className="devices-empty">
          <p>{t("devices.noMatch")}</p>
          <button
            type="button"
            className="text-btn"
            onClick={() => {
              setQuery("");
              setOsFilter("all");
              search.current?.focus();
            }}
          >
            {t("devices.clearSearch")}
          </button>
        </div>
      ) : (
        <div className="devices-empty">
          <img src={devicesIllustration} width="220" height="138" alt="" />
          <div>
            <h3>{t("devices.none")}</h3>
            {saved && <p>{t("devices.empty")}</p>}
          </div>
        </div>
      )}

      {!saved && devices.length > 0 && (
        <p className="card-foot">
          <IconHistory size={16} />
          {t("devices.hintWeb")}
        </p>
      )}
    </section>
  );
}

function DeviceCard({
  device,
  thumb,
  pinned,
  presence,
  session,
  disabled,
  onSelect,
  onOpen,
  onForget,
}: {
  device: SavedDevice;
  thumb?: string;
  pinned: boolean;
  presence?: boolean;
  session?: RemoteSession;
  disabled: boolean;
  onSelect: () => void;
  onOpen: () => void;
  onForget: () => void;
}) {
  const t = useT();
  useSession(session);
  const title = deviceTitle(device);
  const deviceOffline = !session && presence === false;
  const actionDisabled = disabled || deviceOffline;
  const status = session
    ? session.state === "live" ? t("devices.open") : sessionStateText(session)
    : relativeTime(device.lastUsed, Date.now(), getLang() === "zh" ? "zh-CN" : "en");

  return (
    <li className={`device-card ${session ? "open" : ""} ${deviceOffline ? "is-offline" : ""}`}>
      <button type="button" className="device-card-thumb" onClick={onSelect}>
        <DeviceCover device={device} thumb={thumb} compact />
        <span className="device-card-thumb-overlay">
          <span>{t("devices.viewDetail")}</span>
        </span>
        {presence !== undefined && (
          <span className={`device-card-presence ${presence ? "online" : "offline"}`}>
            <span className="dot" />
            {t(presence ? "devices.online" : "devices.offline")}
          </span>
        )}
        {pinned && (
          <span className="device-card-pin">
            <IconPin size={11} />
            {t("home.pinned")}
          </span>
        )}
      </button>

      <div className="device-card-body">
        <div className="device-card-top">
          <button type="button" className="device-card-meta" onClick={onSelect}>
            <span className="device-card-name-row">
              <DeviceOsIcon os={device.os} size={15} />
              <span className="device-name ellipsis">{title}</span>
            </span>
            <span className="device-sub">
              {session && <span className={`dot ${session.state}`} />}
              <span>{fmtCode(device.code)}</span>
              {status && <span className="ellipsis">· {status}</span>}
            </span>
          </button>
          <button
            type="button"
            className="icon-btn device-card-del"
            title={t("devices.forget")}
            aria-label={`${t("devices.forget")} ${title}`}
            onClick={onForget}
          >
            <IconTrash size={15} />
          </button>
        </div>

        <div className="device-card-actions">
          <button
            type="button"
            className="primary-btn small device-card-connect"
            disabled={actionDisabled && !session}
            onClick={onOpen}
          >
            <IconPlay size={11} />
            <span>{session ? t("devices.open") : deviceOffline ? t("devices.offline") : t("connect.desktop")}</span>
          </button>
          <button
            type="button"
            className="ghost-btn small"
            disabled={actionDisabled}
            title={t("devices.files")}
            onClick={() => void openFiles(device.code)}
          >
            <IconFolder size={14} />
            <span>{t("connect.files")}</span>
          </button>
          <button
            type="button"
            className="ghost-btn small"
            disabled={actionDisabled}
            title={t("devices.terminal")}
            onClick={() => void openTerminal(device.code)}
          >
            <IconTerminal size={14} />
            <span>{t("connect.terminal")}</span>
          </button>
        </div>
      </div>
    </li>
  );
}
