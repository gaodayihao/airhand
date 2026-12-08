import { useState } from "react";
import type { PrivacyMode } from "../lib/api";
import { t } from "../lib/i18n";
import { PRESET_THUMBS, PRIVACY_PRESETS, type PrivacyPresetId } from "../lib/privacy";
import type { RemoteSession } from "../lib/session";
import { store, useStore } from "../lib/store";
import { IconShield, IconShieldOff } from "./Icons";

/** 对方现在开着隐私屏 / 正在打开 */
export const privacyLive = (s: RemoteSession) => s.privacyState === "on" || s.privacyState === "starting";

/** 防窥模式在对方那里能不能选，不能的原因 */
function modeBlocked(s: RemoteSession, mode: PrivacyMode): string | null {
  if (mode === "off") return null;
  if (s.privacyState === null) return t("security.mode.unsupported");
  if (s.privacyState === "notAllowed") return t("privacy.notAllowed");
  const ok = mode === "overlay" ? s.overlaySupported : s.displayOffSupported;
  if (ok) return null;
  return t(mode === "overlay" ? "security.mode.overlay.unsupported" : "security.mode.displayOff.unsupported");
}

function ToggleItem({
  title,
  hint,
  checked,
  disabled = false,
  onChange,
}: {
  title: string;
  hint?: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (on: boolean) => void;
}) {
  return (
    <label className={`dd-item toggle ${disabled ? "disabled" : ""}`}>
      <span>
        {title}
        {hint && <span className="muted small block">{hint}</span>}
      </span>
      <input
        type="checkbox"
        className="switch"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
    </label>
  );
}

/** `[安全]` 菜单的内容：开关 + 防窥模式 3 选 1 +「设置隐私屏保」图库 */
export function SecurityPanel({ s }: { s: RemoteSession }) {
  const [page, setPage] = useState<"main" | "presets">("main");
  const st = useStore((x) => x);
  const mode: PrivacyMode = privacyLive(s) ? s.privacyActiveMode : "off";

  const sendConfig = () => s.sendSecurityConfig();

  if (page === "presets") {
    const active = privacyLive(s) && s.privacyActiveMode === "overlay" ? (s.privacyActivePreset || st.privacyPreset) : st.privacyPreset;
    return (
      <div className="sec-panel">
        <button className="dd-item sec-back" onClick={() => setPage("main")}>
          ‹ {t("security.presets.back")}
          <span className="muted small">{t("security.presets")}</span>
        </button>
        <div className="dd-sep" />
        <div className="preset-grid">
          {PRIVACY_PRESETS.map((id) => (
            <PresetCard
              key={id}
              id={id}
              using={id === active}
              onPick={() => s.setPrivacyPreset(id)}
            />
          ))}
        </div>
      </div>
    );
  }

  return (
    <div className="sec-panel">
      <ToggleItem
        title={t("security.lockOnEnd")}
        hint={t("security.lockOnEnd.hint")}
        checked={st.lockOnEnd}
        onChange={(on) => {
          store.setLockOnEnd(on);
          sendConfig();
        }}
      />
      <ToggleItem
        title={t("security.hostMute")}
        hint={
          s.securityDetail && st.hostMute && !s.hostMuted
            ? t("security.hostMute.failed", { detail: s.securityDetail })
            : s.hostMuted
              ? t("security.hostMute.on")
              : t("security.hostMute.hint")
        }
        checked={st.hostMute}
        onChange={(on) => {
          store.setHostMute(on);
          sendConfig();
        }}
      />
      <ToggleItem
        title={t("security.restoreAudio")}
        hint={st.hostMute ? t("security.restoreAudio.hint") : t("security.restoreAudio.needMute")}
        checked={st.restoreAudioOnEnd}
        disabled={!st.hostMute}
        onChange={(on) => {
          store.setRestoreAudioOnEnd(on);
          sendConfig();
        }}
      />
      <div className="dd-sep" />
      <ToggleItem
        title={t("security.autoPrivacy")}
        hint={t("security.autoPrivacy.hint")}
        checked={st.autoPrivacy}
        onChange={(on) => store.setAutoPrivacy(on)}
      />
      <div className="dd-sep" />
      <div className="dd-title muted small">{t("security.privacyMode")}</div>
      {(["off", "overlay", "displayOff"] as PrivacyMode[]).map((m) => {
        const blocked = modeBlocked(s, m);
        return (
          <button
            key={m}
            className={`dd-item mode ${mode === m ? "active" : ""} ${blocked ? "disabled" : ""}`}
            disabled={blocked !== null}
            onClick={() => s.setPrivacy(m)}
            title={blocked ?? undefined}
          >
            {m === "off" ? <IconShieldOff size={16} /> : <IconShield size={16} />}
            <span>
              {t(`security.mode.${m}`)}
              <span className="muted small block">{blocked ?? t(`security.mode.${m}.hint`)}</span>
            </span>
            {mode === m && <span className="sec-check">✓</span>}
          </button>
        );
      })}
      {s.privacyState === "failed" && (
        <div className="dd-foot muted small">{t("privacy.failed", { detail: s.privacyDetail ?? "—" })}</div>
      )}
      {(mode === "overlay" || (mode === "off" && s.overlaySupported)) && (
        <button className="dd-item" onClick={() => setPage("presets")}>
          <span>{t("security.presets")}</span>
          <span className="muted small">{t(`privacyPreset.${st.privacyPreset}`)} ›</span>
        </button>
      )}
      <div className="dd-sep" />
      <div className="dd-foot muted small">{t("security.note")}</div>
    </div>
  );
}

/** 图库里的一张预设卡片：插画用缩略图，代码绘制的 3 套用 CSS 预览（和对方屏幕上的样子一致） */
function PresetCard({ id, using, onPick }: { id: PrivacyPresetId; using: boolean; onPick: () => void }) {
  const thumb = PRESET_THUMBS[id];
  return (
    <button className={`preset-card ${using ? "using" : ""}`} onClick={onPick} aria-pressed={using}>
      <div className={`preset-thumb preset-${id}`}>
        {thumb ? (
          <img src={thumb} alt="" draggable={false} />
        ) : id === "black" ? (
          <IconShield size={26} />
        ) : id === "bsod" ? (
          <>
            <span className="bsod-face">:)</span>
            <span className="bsod-line" />
          </>
        ) : (
          <pre>{"[codex] analyzing...\n[build] cargo check ok\n[test] 128 passed"}</pre>
        )}
        {using && <span className="preset-badge">{t("security.presets.using")}</span>}
      </div>
      <span className="preset-name">{t(`privacyPreset.${id}`)}</span>
      <span className="muted small">{t(`privacyPreset.${id}.desc`)}</span>
    </button>
  );
}
