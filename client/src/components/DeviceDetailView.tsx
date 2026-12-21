import { useEffect, useRef, useState } from "react";
import { cancelConnect, fmtCode, forgetDevice, openFiles, openSession, openTerminal, renameDevice, restoreDevice, setAutoHostMute, setAutoPrivacy, setDeviceQuality } from "../lib/actions";
import { api, type SavedDevice } from "../lib/api";
import { bestCodec } from "../lib/codec";
import { requestsPairing } from "../lib/connection-form";
import { deviceTitle, relativeTime } from "../lib/devices";
import { deviceOsKind } from "../lib/home-prefs";
import { getLang, useT } from "../lib/i18n";
import { problemText, sessionStateText } from "../lib/messages";
import { OS } from "../lib/platform";
import { CODEC_LABEL, matchPreset, PRESETS, presetDesc, presetName, presetSettings } from "../lib/presets";
import type { DesktopMode } from "../lib/session";
import { isDesktop, store, useSession, useStore } from "../lib/store";
import { DeviceCover, DeviceOsIcon } from "./DeviceCover";
import {
  IconAppWindow,
  IconCheck,
  IconClose,
  IconCopy,
  IconExtension,
  IconEye,
  IconFolder,
  IconMore,
  IconPencil,
  IconPin,
  IconPlay,
  IconTerminal,
  IconWarn,
} from "./Icons";

export function DeviceDetailView({ device }: { device: SavedDevice }) {
  const t = useT();
  const sessions = useStore((s) => s.sessions);
  const pinnedCodes = useStore((s) => s.pinnedCodes);
  const deviceThumbs = useStore((s) => s.deviceThumbs);
  const presence = useStore((s) => s.devicePresence[device.code]);
  const draft = useStore((s) => s.draft);
  const decoders = useStore((s) => s.decoders);
  const online = useStore((s) => s.server.state === "connected");
  const autoPrivacy = useStore((s) => s.autoPrivacy);
  const hostMute = useStore((s) => s.hostMute);
  const captureSystemKeys = useStore((s) => s.captureSystemKeys);

  const openDesktop = sessions.filter(isDesktop).find((s) => s.code === device.code && s.mode === "desktop");
  useSession(openDesktop);

  const [editing, setEditing] = useState(false);
  const [nameDraft, setNameDraft] = useState("");
  const [menuOpen, setMenuOpen] = useState(false);
  const [copiedCode, setCopiedCode] = useState(false);
  const [removed, setRemoved] = useState<SavedDevice | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setEditing(false);
    setMenuOpen(false);
    setCopiedCode(false);
  }, [device.code]);

  useEffect(() => {
    if (!copiedCode) return;
    const id = window.setTimeout(() => setCopiedCode(false), 1800);
    return () => clearTimeout(id);
  }, [copiedCode]);

  useEffect(() => {
    if (!removed) return;
    const id = window.setTimeout(() => setRemoved(null), 6000);
    return () => clearTimeout(id);
  }, [removed]);

  useEffect(() => {
    if (!menuOpen) return;
    const onDown = (e: PointerEvent) => {
      if (!menuRef.current?.contains(e.target as Node)) setMenuOpen(false);
    };
    window.addEventListener("pointerdown", onDown);
    return () => window.removeEventListener("pointerdown", onDown);
  }, [menuOpen]);

  const title = deviceTitle(device);
  const osKind = deviceOsKind(device.os);
  const isPinned = pinnedCodes.includes(device.code);
  const thumb = deviceThumbs[device.code];
  const codec = bestCodec(decoders);
  const activePreset = (device.quality && matchPreset(device.quality)) ?? draft.preset;
  const customQuality = device.quality && !matchPreset(device.quality);
  const busyForThis = draft.busy && draft.code === device.code;
  const deviceOffline = !openDesktop && presence === false;
  const disabled = draft.busy || !online || deviceOffline;
  const showError = draft.error && draft.code === device.code && !requestsPairing(draft.error.kind);
  const statusText = openDesktop
    ? openDesktop.state === "live" ? t("devices.open") : sessionStateText(openDesktop)
    : relativeTime(device.lastUsed, Date.now(), getLang() === "zh" ? "zh-CN" : "en");

  const startDesktop = (mode: DesktopMode = "desktop") => {
    const existing = mode === "desktop" ? openDesktop : undefined;
    if (existing) {
      store.setView(existing.id);
      if (existing.state === "closed") existing.reconnect();
      return;
    }
    if (disabled) return;
    if (!device.quality && !codec) return;
    void openSession(device.code, device.quality ?? presetSettings(draft.preset, codec!), { mode });
  };

  const commitRename = () => {
    renameDevice(device.code, nameDraft);
    setEditing(false);
  };

  const copyCode = async () => {
    try {
      await navigator.clipboard.writeText(device.code);
      setCopiedCode(true);
    } catch {
      // ignore
    }
  };

  const quickActions = [
    { id: "files", label: t("connect.files"), icon: IconFolder, onClick: () => void openFiles(device.code), show: true },
    { id: "terminal", label: t("connect.terminal"), icon: IconTerminal, onClick: () => void openTerminal(device.code), show: true },
    { id: "viewOnly", label: t("connect.viewOnly"), icon: IconEye, onClick: () => startDesktop("viewOnly"), show: true },
    { id: "extension", label: t("connect.extension"), icon: IconExtension, onClick: () => startDesktop("extension"), show: osKind !== "android" && osKind !== "ios" },
    { id: "application", label: t("connect.application"), icon: IconAppWindow, onClick: () => startDesktop("application"), show: osKind === "windows" },
  ].filter((a) => a.show);

  return (
    <div className="device-detail">
      {removed && (
        <div className="undo-bar" role="status">
          <span className="ellipsis">{t("devices.removed", { name: deviceTitle(removed) })}</span>
          <button
            type="button"
            className="text-btn"
            onClick={() => {
              restoreDevice(removed);
              store.selectHomeDevice(removed.code);
              setRemoved(null);
            }}
          >
            {t("devices.undo")}
          </button>
        </div>
      )}

      <header className="detail-head">
        <div className="detail-identity">
          <div className="detail-os-box">
            <DeviceOsIcon os={device.os} size={22} />
          </div>
          <div className="detail-title-col">
            {editing ? (
              <form
                className="detail-rename-form"
                onSubmit={(e) => {
                  e.preventDefault();
                  commitRename();
                }}
              >
                <input
                  className="text-input detail-rename-input"
                  autoFocus
                  maxLength={60}
                  value={nameDraft}
                  aria-label={t("devices.rename")}
                  onFocus={(e) => e.currentTarget.select()}
                  onKeyDown={(e) => {
                    if (e.key === "Escape") setEditing(false);
                  }}
                  onChange={(e) => setNameDraft(e.currentTarget.value)}
                />
                <button type="submit" className="primary-btn small">{t("devices.saveRename")}</button>
                <button type="button" className="ghost-btn small" onClick={() => setEditing(false)}>
                  {t("devices.cancelRename")}
                </button>
              </form>
            ) : (
              <div className="detail-title-row">
                <h1 className="detail-title ellipsis">{title}</h1>
                <button
                  type="button"
                  className="icon-btn detail-edit-btn"
                  title={t("devices.rename")}
                  aria-label={t("devices.rename")}
                  onClick={() => {
                    setNameDraft(title);
                    setEditing(true);
                  }}
                >
                  <IconPencil size={14} />
                </button>
                {device.os && <span className="badge">{device.os}</span>}
                {presence !== undefined && (
                  <span className={`presence-pill ${presence ? "online" : "offline"}`}>
                    <span className="dot" />
                    {t(presence ? "devices.online" : "devices.offline")}
                  </span>
                )}
                {isPinned && (
                  <span className="badge pinned">
                    <IconPin size={11} />
                    {t("home.pinned")}
                  </span>
                )}
              </div>
            )}
            <div className="detail-sub-row">
              <button
                type="button"
                className="detail-code-btn"
                title={t("host.copyCode")}
                onClick={() => void copyCode()}
              >
                <span>{fmtCode(device.code)}</span>
                {copiedCode ? <IconCheck size={13} /> : <IconCopy size={13} />}
              </button>
              {statusText && (
                <>
                  <span aria-hidden>·</span>
                  <span className="detail-status">
                    {openDesktop && <span className={`dot ${openDesktop.state}`} />}
                    {statusText}
                  </span>
                </>
              )}
            </div>
          </div>
        </div>

        <div className="detail-head-actions">
          <button
            type="button"
            className="primary-btn"
            disabled={disabled && !openDesktop}
            onClick={() => startDesktop("desktop")}
          >
            <IconPlay size={13} />
            <span>{openDesktop ? t("devices.open") : t("devices.connectDesktop")}</span>
          </button>

          <div className="menu-anchor" ref={menuRef}>
            <button
              type="button"
              className="ghost-btn icon-only"
              title={t("devices.more")}
              aria-label={t("devices.more")}
              aria-expanded={menuOpen}
              onClick={() => setMenuOpen((v) => !v)}
            >
              <IconMore size={16} />
            </button>
            {menuOpen && (
              <div className="popover dropdown detail-more-menu" role="menu">
                <button
                  type="button"
                  className="dd-item"
                  role="menuitem"
                  onClick={() => {
                    store.togglePinDevice(device.code);
                    setMenuOpen(false);
                  }}
                >
                  <span>{t(isPinned ? "home.unpin" : "home.pin")}</span>
                </button>
                <button
                  type="button"
                  className="dd-item"
                  role="menuitem"
                  onClick={() => {
                    setNameDraft(title);
                    setEditing(true);
                    setMenuOpen(false);
                  }}
                >
                  <span>{t("devices.rename")}</span>
                </button>
                <div className="dd-sep" />
                <button
                  type="button"
                  className="dd-item danger"
                  role="menuitem"
                  onClick={() => {
                    setMenuOpen(false);
                    forgetDevice(device.code);
                    setRemoved(device);
                  }}
                >
                  <span>{t("devices.forget")}</span>
                </button>
              </div>
            )}
          </div>
        </div>
      </header>

      {busyForThis && (
        <div className="alert detail-busy" role="status">
          <span className="spinner tiny" />
          <span className="alert-text">{t("devices.connecting", { name: title })}</span>
          <button type="button" className="ghost-btn small" onClick={cancelConnect}>
            <IconClose size={14} />
            {t("connect.cancel")}
          </button>
        </div>
      )}

      {showError && (
        <div className="alert bad" role="alert">
          <IconWarn size={16} />
          <span className="alert-text">{problemText(draft.error!)}</span>
        </div>
      )}

      <section className={`detail-hero-card ${deviceOffline ? "is-offline" : ""}`}>
        <button
          type="button"
          className="detail-hero"
          disabled={disabled && !openDesktop}
          onClick={() => startDesktop("desktop")}
        >
          <DeviceCover device={device} thumb={thumb} />
          <span className="detail-hero-tag">{t(thumb ? "devices.lastSnapshot" : "devices.defaultCover")}</span>
          {deviceOffline ? (
            <span className="detail-hero-offline-badge">{t("devices.offlineHint")}</span>
          ) : (
            <span className="detail-hero-overlay">
              <span className="detail-hero-cta">
                <IconPlay size={14} />
                <span>{openDesktop ? t("devices.open") : t("devices.enterDesktop")}</span>
              </span>
            </span>
          )}
        </button>

        <div className="detail-actions-bar" style={{ gridTemplateColumns: `repeat(${quickActions.length}, minmax(0, 1fr))` }}>
          {quickActions.map((act) => {
            const Icon = act.icon;
            return (
              <button
                key={act.id}
                type="button"
                className="detail-action-btn"
                disabled={disabled}
                onClick={act.onClick}
              >
                <Icon size={16} />
                <span>{act.label}</span>
              </button>
            );
          })}
        </div>
      </section>

      <section className="detail-prefs-card">
        <div className="detail-prefs-head">
          <div>
            <h2 className="detail-prefs-title">{t("devices.prefsTitle")}</h2>
            <p className="detail-prefs-hint">{t("devices.prefsHint", { name: title })}</p>
          </div>
          {codec && <span className="codec-hint">{t("connect.prefer", { codec: CODEC_LABEL[codec] })}</span>}
        </div>

        <div className="detail-presets-wrap">
          <div className="segmented detail-presets" role="group" aria-label={t("connect.quality")}>
            {PRESETS.map(({ id }) => {
              const active = !customQuality && activePreset === id;
              return (
                <button
                  key={id}
                  type="button"
                  className={active ? "active" : ""}
                  aria-pressed={active}
                  disabled={!codec}
                  onClick={() => codec && setDeviceQuality(device.code, presetSettings(id, codec))}
                >
                  {presetName(id)}
                </button>
              );
            })}
          </div>
          <p className="field-hint">
            {customQuality
              ? t("connect.customQuality")
              : presetDesc(activePreset)}
          </p>
        </div>

        <div className="detail-toggles">
          {(osKind === "windows" || osKind === "macos") && (
            <label className="detail-toggle" title={t("devices.autoPrivacyHint")}>
              <span>{t("devices.autoPrivacy")}</span>
              <input
                type="checkbox"
                className="switch"
                checked={device.autoPrivacy === true}
                onChange={(e) => setAutoPrivacy(device.code, e.currentTarget.checked)}
              />
            </label>
          )}
          {osKind !== "android" && osKind !== "ios" && (
            <label className="detail-toggle" title={t("devices.autoHostMuteHint")}>
              <span>{t("devices.autoHostMute")}</span>
              <input
                type="checkbox"
                className="switch"
                checked={device.autoHostMute === true}
                onChange={(e) => setAutoHostMute(device.code, e.currentTarget.checked)}
              />
            </label>
          )}
          <label className="detail-toggle">
            <span>{t("security.autoPrivacy")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={autoPrivacy}
              onChange={(e) => store.setAutoPrivacy(e.currentTarget.checked)}
            />
          </label>
          <label className="detail-toggle">
            <span>{t("security.hostMute")}</span>
            <input
              type="checkbox"
              className="switch"
              checked={hostMute}
              onChange={(e) => store.setHostMute(e.currentTarget.checked)}
            />
          </label>
          {api.kind === "desktop" && OS === "win" && (
            <label className="detail-toggle">
              <span>{t("session.captureSystemKeys")}</span>
              <input
                type="checkbox"
                className="switch"
                checked={captureSystemKeys}
                onChange={(e) => store.setCaptureSystemKeys(e.currentTarget.checked)}
              />
            </label>
          )}
        </div>
      </section>
    </div>
  );
}
