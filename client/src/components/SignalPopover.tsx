// 第二行的信号按钮（信号柱 + 连接时长）和点开的连接详情卡。
// 详情卡里不放任何公网 IP（见 docs/controller-ui-redesign-plan.md 的隐私红线）。
import { useEffect, useState } from "react";
import type { PathMode } from "../lib/api";
import { t, useT } from "../lib/i18n";
import { sessionStateText } from "../lib/messages";
import { CODEC_LABEL } from "../lib/presets";
import type { RemoteSession } from "../lib/session";
import { PATH_MODES, store } from "../lib/store";
import { IconSignal } from "./Icons";
import { Popover } from "./Popover";
import { fmtKbps } from "./QualityPanel";

/** 毫秒 → `HH:MM:SS` */
export function fmtDuration(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(Math.floor(total / 3600))}:${p(Math.floor((total % 3600) / 60))}:${p(total % 60)}`;
}

/** 每秒刷新一次的当前时间（`active` 为假时不走表） */
function useNow(active: boolean, win: Window = window): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const id = win.setInterval(() => setNow(Date.now()), 1000);
    return () => win.clearInterval(id);
  }, [active, win]);
  return now;
}

/** 信号强度：延迟 < 60ms 绿、< 150ms 橙、其余红，没连上灰。返回亮几格和样式类 */
export function signalLevel(s: RemoteSession): { level: number; cls: string } {
  if (s.state !== "live") return { level: 0, cls: "off" };
  const rtt = s.stats.rttMs;
  if (rtt == null) return { level: 2, cls: "off" };
  if (rtt < 60) return { level: 4, cls: "good" };
  if (rtt < 150) return { level: 3, cls: "ok" };
  return { level: 2, cls: "bad" };
}

export function SignalButton({
  s,
  open,
  onToggle,
  onClose,
  win = window,
}: {
  s: RemoteSession;
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
  win?: Window;
}) {
  useT();
  const live = s.state === "live";
  const now = useNow(live, win);
  const { level, cls } = signalLevel(s);
  const elapsed = live && s.connectedAt !== null ? fmtDuration(now - s.connectedAt) : null;
  return (
    <div className="menu-anchor">
      <button
        className={`signal-pill ${cls} ${open ? "on" : ""}`}
        title={t("signal.tip")}
        onMouseDown={(e) => e.preventDefault()}
        onClick={onToggle}
      >
        <IconSignal size={16} level={level} />
        <span className="signal-time">{elapsed ?? sessionStateText(s)}</span>
      </button>
      {open && (
        <Popover className="signal-card left" onClose={onClose} win={win}>
          <SignalCard s={s} />
        </Popover>
      )}
    </div>
  );
}

function Row({ label, value }: { label: string; value: string }) {
  return (
    <div className="sc-row">
      <span className="sc-label">{label}</span>
      <span className="sc-value">{value}</span>
    </div>
  );
}

function families(mask: number | null): string {
  return mask === 3 ? "IPv4 · IPv6" : mask === 2 ? "IPv6" : mask === 1 ? "IPv4" : "—";
}

function pathLatency(ms: number | null): string {
  return ms === null ? "—" : `${ms < 10 ? ms.toFixed(1) : Math.round(ms)} ms`;
}

function SignalCard({ s }: { s: RemoteSession }) {
  const st = s.stats;
  const live = s.state === "live";
  const { cls } = signalLevel(s);
  const rtt = st.rttMs != null ? Math.round(st.rttMs) : null;
  const fmtOpt = (v: string | null | undefined) => (v ? v : "—");
  return (
    <div className="signal-body">
      <div className={`sc-head ${cls}`}>
        <IconSignal size={18} level={signalLevel(s).level} />
        <span>{live ? (rtt != null ? t("signal.latency", { ms: rtt }) : t("signal.latencyNone")) : sessionStateText(s)}</span>
      </div>
      {live && (
        <>
          <div className="sc-group">
            <Row label={t("signal.decode")} value={`${st.decodeMs.toFixed(1)} ms`} />
            <Row label={t("signal.fps")} value={`${Math.round(st.fps)} fps`} />
            <Row label={t("signal.bandwidth")} value={fmtKbps(st.kbps)} />
            <Row label={t("signal.jitter")} value={st.jitterMs != null ? `${st.jitterMs.toFixed(1)} ms` : "—"} />
            <Row label={t("signal.stall")} value={`${st.stallPct.toFixed(1)} %`} />
          </div>
          <div className="sc-group">
            <Row label={t("signal.channel")} value={st.width > 0 && st.direct !== null ? (st.direct ? t("signal.direct") : t("signal.relayed")) : "—"} />
            <div className="sc-row" style={{ alignItems: "center" }}>
              <span className="sc-label">{t("pathMode.title")}</span>
              <div className="segmented" role="group" aria-label={t("pathMode.title")}>
                {PATH_MODES.map((m: PathMode) => (
                  <button
                    key={m}
                    className={s.pathMode === m ? "active" : ""}
                    aria-pressed={s.pathMode === m}
                    onClick={() => {
                      store.setPathMode(m);
                      s.setPathMode(m);
                    }}
                  >
                    {t(`pathMode.${m}`)}
                  </button>
                ))}
              </div>
            </div>
            {st.route && (
              <>
                <div className="sc-note" role="status">{t(`route.state.${st.route.state}`)}</div>
                {st.route.state !== "relayOnly" && s.pathMode !== "relay" && (
                  <>
                    {(st.route.directMs !== null || st.route.relayMs !== null) && (
                      <>
                        <Row label={t("route.directRtt")} value={pathLatency(st.route.directMs)} />
                        <Row label={t("route.relayRtt")} value={pathLatency(st.route.relayMs)} />
                      </>
                    )}
                    {st.route.family && <Row label={t("route.family")} value={`IPv${st.route.family}`} />}
                    <Row label={t("route.local")} value={families(st.route.localObserved)} />
                    <Row label={t("route.peer")} value={families(st.route.peerObserved)} />
                    {st.route.round > 0 && <Row label={t("route.round")} value={String(st.route.round)} />}
                  </>
                )}
              </>
            )}
            <Row label={t("signal.safety")} value={fmtOpt(s.safety)} />
            <Row label={t("signal.hostOs")} value={fmtOpt(s.hostOs)} />
            <Row label={t("signal.hostVersion")} value={fmtOpt(s.hostVersion)} />
          </div>
          <div className="sc-group">
            <Row
              label={t("signal.codec")}
              value={s.encoder ? (s.encoder.hardware ? t("signal.codecHw") : t("signal.codecSw")) : "—"}
            />
            <Row label={t("signal.format")} value={s.encoder ? CODEC_LABEL[s.encoder.codec] : "—"} />
            <Row label={t("signal.resolution")} value={st.width > 0 ? `${st.width}×${st.height}` : "—"} />
            {s.captureMethod && <Row label={t("signal.capture")} value={s.captureMethod} />}
          </div>
        </>
      )}
    </div>
  );
}
