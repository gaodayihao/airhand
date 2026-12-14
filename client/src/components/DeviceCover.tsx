import type { SavedDevice } from "../lib/api";
import { deviceOsKind, type DeviceOsKind } from "../lib/home-prefs";
import { IconApple, IconLinux, IconMonitor, IconPhone, IconWindows } from "./Icons";

export function DeviceOsIcon({ os, size = 16 }: { os: string; size?: number }) {
  const kind = deviceOsKind(os);
  if (kind === "windows") {
    return (
      <span className="os-icon windows" aria-hidden>
        <IconWindows size={size} />
      </span>
    );
  }
  if (kind === "macos") {
    return (
      <span className="os-icon macos" aria-hidden>
        <IconApple size={size} />
      </span>
    );
  }
  if (kind === "android" || kind === "ios") {
    return (
      <span className="os-icon mobile" aria-hidden>
        <IconPhone size={size} />
      </span>
    );
  }
  if (kind === "linux") {
    return (
      <span className="os-icon linux" aria-hidden>
        <IconLinux size={size} />
      </span>
    );
  }
  return (
    <span className="os-icon other" aria-hidden>
      <IconMonitor size={size} />
    </span>
  );
}

function DefaultArtwork({ kind, compact }: { kind: DeviceOsKind; compact?: boolean }) {
  if (kind === "windows") {
    return (
      <div className={`cover-art win ${compact ? "compact" : ""}`} aria-hidden>
        <div className="cover-win-card">
          <div className="cover-win-bar"><span /><span /><span /></div>
          <div className="cover-win-body">
            <div className="cover-win-side" />
            <div className="cover-win-main" />
          </div>
        </div>
        <div className="cover-win-taskbar"><span /><span /><span /><span /></div>
      </div>
    );
  }
  if (kind === "macos") {
    return (
      <div className={`cover-art mac ${compact ? "compact" : ""}`} aria-hidden>
        <div className="cover-mac-bar"><span>Finder</span></div>
        <div className="cover-mac-win">
          <div className="cover-mac-dots"><span /><span /><span /></div>
          <div className="cover-mac-tiles"><span /><span /><span /></div>
        </div>
        <div className="cover-mac-dock"><span /><span /><span /><span /></div>
      </div>
    );
  }
  if (kind === "android" || kind === "ios") {
    return (
      <div className={`cover-art mobile ${compact ? "compact" : ""}`} aria-hidden>
        <div className="cover-phone-frame">
          <div className="cover-phone-grid"><span /><span /><span /><span /></div>
          <div className="cover-phone-bar" />
        </div>
      </div>
    );
  }
  return (
    <div className={`cover-art generic ${compact ? "compact" : ""}`} aria-hidden>
      <div className="cover-generic-badge">
        {kind === "linux" ? <IconLinux size={compact ? 22 : 30} /> : <IconMonitor size={compact ? 22 : 30} />}
      </div>
    </div>
  );
}

export function DeviceCover({
  device,
  thumb,
  compact,
}: {
  device: SavedDevice;
  thumb?: string;
  compact?: boolean;
}) {
  const kind = deviceOsKind(device.os);
  if (thumb) {
    return <img className="cover-img" src={thumb} alt="" draggable={false} />;
  }
  return <DefaultArtwork kind={kind} compact={compact} />;
}
