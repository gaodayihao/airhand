import type { SavedDevice } from "./api";
import { THUMB_STYLES, applyThumbFilter, type ThumbStyle } from "./thumb-filter.ts";

export { THUMB_STYLES, type ThumbStyle };

const PINNED_KEY = "airhand.pinnedDevices";
const THUMBS_KEY = "airhand.deviceThumbs";
const THUMB_STYLE_KEY = "airhand.thumbStyle";
const MAX_THUMBS = 12;
const THUMB_WIDTH = 960;
const THUMB_HEIGHT = 540;

export type DeviceOsKind = "windows" | "macos" | "linux" | "android" | "ios" | "other";

export function deviceOsKind(os: string): DeviceOsKind {
  const s = os.trim().toLowerCase();
  if (!s) return "other";
  if (s.includes("win")) return "windows";
  if (s.includes("mac") || s.includes("darwin") || s.includes("os x")) return "macos";
  if (s.includes("android")) return "android";
  if (s.includes("ios") || s.includes("iphone") || s.includes("ipad")) return "ios";
  if (s.includes("linux") || s.includes("ubuntu") || s.includes("debian") || s.includes("arch") || s.includes("fedora")) {
    return "linux";
  }
  return "other";
}

export function loadPinnedCodes(): string[] {
  try {
    const raw = globalThis.localStorage?.getItem(PINNED_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return [...new Set(parsed.filter((x): x is string => typeof x === "string" && /^\d{6}$/.test(x)))];
  } catch {
    return [];
  }
}

export function savePinnedCodes(codes: readonly string[]): void {
  try {
    globalThis.localStorage?.setItem(PINNED_KEY, JSON.stringify(codes));
  } catch {
    // 忽略存储配额或隐私模式异常
  }
}

export function togglePinnedCode(codes: readonly string[], code: string): string[] {
  return codes.includes(code) ? codes.filter((c) => c !== code) : [code, ...codes];
}

export function sortDevicesWithPins(devices: readonly SavedDevice[], pinned: readonly string[]): SavedDevice[] {
  if (pinned.length === 0) return [...devices];
  const pinSet = new Set(pinned);
  const top: SavedDevice[] = [];
  const rest: SavedDevice[] = [];
  for (const d of devices) {
    if (pinSet.has(d.code)) top.push(d);
    else rest.push(d);
  }
  return [...top, ...rest];
}

export function loadDeviceThumbs(): Record<string, string> {
  try {
    const raw = globalThis.localStorage?.getItem(THUMBS_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: Record<string, string> = {};
    for (const [k, v] of Object.entries(parsed)) {
      if (/^\d{6}$/.test(k) && typeof v === "string" && v.startsWith("data:image/")) {
        out[k] = v;
      }
    }
    return out;
  } catch {
    return {};
  }
}

function writeThumbs(map: Record<string, string>): void {
  try {
    globalThis.localStorage?.setItem(THUMBS_KEY, JSON.stringify(map));
  } catch {
    // 若超出 localStorage 配额，丢弃最旧的一半再试一次
    try {
      const entries = Object.entries(map).slice(-Math.max(1, Math.floor(MAX_THUMBS / 2)));
      globalThis.localStorage?.setItem(THUMBS_KEY, JSON.stringify(Object.fromEntries(entries)));
    } catch {
      // ignore
    }
  }
}

export function saveDeviceThumb(
  prev: Record<string, string>,
  code: string,
  dataUrl: string,
): Record<string, string> {
  if (!dataUrl.startsWith("data:image/")) return prev;
  const next: Record<string, string> = {};
  for (const [k, v] of Object.entries(prev)) {
    if (k !== code) next[k] = v;
  }
  next[code] = dataUrl;
  const keys = Object.keys(next);
  if (keys.length > MAX_THUMBS) {
    for (const drop of keys.slice(0, keys.length - MAX_THUMBS)) delete next[drop];
  }
  writeThumbs(next);
  return next;
}

export function removeDeviceThumb(prev: Record<string, string>, code: string): Record<string, string> {
  if (!(code in prev)) return prev;
  const next = { ...prev };
  delete next[code];
  writeThumbs(next);
  return next;
}

export function loadThumbStyle(): ThumbStyle {
  const injected = (globalThis as { __AIRHAND_THUMB_STYLE__?: unknown }).__AIRHAND_THUMB_STYLE__;
  if (typeof injected === "string" && (THUMB_STYLES as readonly string[]).includes(injected)) {
    return injected as ThumbStyle;
  }
  try {
    const raw = globalThis.localStorage?.getItem(THUMB_STYLE_KEY);
    if (raw && (THUMB_STYLES as readonly string[]).includes(raw)) return raw as ThumbStyle;
  } catch {
    // 忽略隐私模式或存储异常
  }
  return "painting";
}

export function saveThumbStyle(style: ThumbStyle): void {
  try {
    globalThis.localStorage?.setItem(THUMB_STYLE_KEY, style);
  } catch {
    // 忽略存储配额或隐私模式异常
  }
}

export function captureCanvasThumb(canvas: HTMLCanvasElement | undefined, style: ThumbStyle = "painting"): string | null {
  if (!canvas || typeof document === "undefined") return null;
  if (canvas.width <= 0 || canvas.height <= 0) return null;
  try {
    const scale = Math.min(THUMB_WIDTH / canvas.width, THUMB_HEIGHT / canvas.height, 1);
    const w = Math.max(1, Math.round(canvas.width * scale));
    const h = Math.max(1, Math.round(canvas.height * scale));
    const out = document.createElement("canvas");
    out.width = w;
    out.height = h;
    const ctx = out.getContext("2d");
    if (!ctx) return null;
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(canvas, 0, 0, w, h);
    if (style !== "original") {
      const imgData = ctx.getImageData(0, 0, w, h);
      applyThumbFilter(imgData.data, w, h, style);
      ctx.putImageData(imgData, 0, 0);
    }
    const webp = out.toDataURL("image/webp", 0.78);
    if (webp.startsWith("data:image/webp")) return webp;
    const jpeg = out.toDataURL("image/jpeg", 0.82);
    return jpeg.startsWith("data:image/") ? jpeg : null;
  } catch {
    return null;
  }
}

export function blobToDataUrl(blob: Blob): Promise<string | null> {
  if (typeof FileReader === "undefined") return Promise.resolve(null);
  return new Promise((resolve) => {
    const reader = new FileReader();
    reader.onload = () => {
      const res = typeof reader.result === "string" ? reader.result : null;
      resolve(res && res.startsWith("data:image/") ? res : null);
    };
    reader.onerror = () => resolve(null);
    reader.readAsDataURL(blob);
  });
}
