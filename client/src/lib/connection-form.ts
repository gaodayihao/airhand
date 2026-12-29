import type { ExtensionPosition, ExtensionResolution, VirtualMonitor } from "./api";

// 主页上的设备编号：输入时允许不完整的值，提交时才检查长度。配对码可以 0 开头。
export const codeDigits = (text: string) => text.normalize("NFKC").replace(/\D/g, "");
export const validControlCode = (code: string) => /^[1-9]\d{5}$/.test(code);
export const validPairing = (pairing: string) => /^\d{6}$/.test(pairing);

export const LAN_DEFAULT_PORT = 4434;
const LAN_PREFIX = "airhand://lan/";

function validLanIpv4(host: string): string | null {
  const parts = host.split(".");
  if (parts.length !== 4) return null;
  const nums = parts.map((p) => (/^\d{1,3}$/.test(p) ? Number(p) : -1));
  if (nums.some((n) => n < 0 || n > 255)) return null;
  const [a, b] = nums;
  if (a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168)) {
    return nums.join(".");
  }
  return null;
}

function validLanIpv6(host: string): string | null {
  if (!host.includes(":") || host.includes("%") || !/^[0-9a-fA-F:]+$/.test(host)) return null;
  const first = host.split(":")[0];
  if (!first) return null;
  const prefix = parseInt(first, 16);
  if (!Number.isFinite(prefix) || prefix < 0xfc00 || prefix > 0xfdff) return null;
  return host.toLowerCase();
}

/** 解析局域网直连地址（私有 IPv4 或 IPv6 ULA，可选端口默认 4434，支持 airhand://lan/ 前缀）。 */
export function parseLanAddress(text: string): string | null {
  let raw = text.trim();
  if (raw.startsWith(LAN_PREFIX)) raw = raw.slice(LAN_PREFIX.length);
  if (!raw || raw.length > 64 || raw.includes("%") || raw.includes("/") || raw.includes("?")) return null;
  let host = raw;
  let port = LAN_DEFAULT_PORT;
  if (raw.startsWith("[")) {
    const end = raw.indexOf("]");
    if (end < 0) return null;
    host = raw.slice(1, end);
    const rest = raw.slice(end + 1);
    if (rest) {
      if (!/^:\d{1,5}$/.test(rest)) return null;
      port = Number(rest.slice(1));
    }
    const ip = validLanIpv6(host);
    if (!ip || port < 1 || port > 65535) return null;
    return `[${ip}]:${port}`;
  }
  const colons = (raw.match(/:/g) ?? []).length;
  if (colons > 1) {
    const ip = validLanIpv6(raw);
    return ip ? `[${ip}]:${port}` : null;
  }
  if (colons === 1) {
    const [h, p] = raw.split(":");
    if (!/^\d{1,5}$/.test(p)) return null;
    host = h;
    port = Number(p);
  }
  const ip = validLanIpv4(host);
  if (!ip || port < 1 || port > 65535) return null;
  return `${ip}:${port}`;
}

export const isLanAddress = (text: string) => parseLanAddress(text) !== null;
export const validTarget = (text: string) => validControlCode(text) || isLanAddress(text);

export function looksLikeLanTarget(text: string): boolean {
  const raw = text.trim();
  return raw.startsWith(LAN_PREFIX) || raw.startsWith("[") || raw.includes(".") || raw.includes(":");
}

/** 粘贴整个编号时替换旧值；短片段沿用普通输入框的选区语义。不把多余数字截成另一台设备的编号。 */
export function pasteCodes(text: string, code: string, start: number, end: number) {
  const digits = codeDigits(text);
  if (digits.length === 12) return { code: digits.slice(0, 6), pairing: digits.slice(6) };
  if (digits.length === 6) return { code: digits, pairing: "" };
  const next = code.slice(0, start) + digits + code.slice(end);
  if (!digits || next.length > 6) return null;
  return { code: next, pairing: "" };
}

export function requestsPairing(kind?: string) {
  return kind === "pairingRequired" || kind === "pairingFailed" || kind === "pairingUnavailable" || kind === "hostKeyChanged";
}

export interface ResolutionDraft {
  local: boolean;
  position?: ExtensionPosition;
  /** 本机模式未指定方向时跟随屏幕；自定义默认按输入的宽高。 */
  landscape?: boolean;
  followCustom?: boolean;
  width: string;
  height: string;
}

export interface ExtensionChoice extends ExtensionResolution { follow?: boolean; position?: ExtensionPosition }
export const ORIENTATIONS = ["follow", "landscape", "portrait"] as const;
export type Orientation = typeof ORIENTATIONS[number];

export function oriented(size: ExtensionResolution, landscape: boolean): ExtensionResolution {
  const { width, height } = size;
  return (width > height) === landscape ? { width, height } : { width: height, height: width };
}

function validSize({ width, height }: ExtensionResolution) {
  return Number.isInteger(width) && Number.isInteger(height) && width >= 320 && width <= 8192
    && height >= 320 && height <= 8192 && width * height <= 8192 * 4320;
}

/** 与 airhand_proto::session::valid_virtual_layout 一致。整组共享一块 8K 的像素预算。 */
export function validVirtualLayout(monitors: VirtualMonitor[]) {
  return Array.isArray(monitors) && monitors.length <= 4
    && monitors.every(m => m?.settings && validSize(m.settings) && m.settings.follow === false
      && [0, 1, 100, 125, 150, 175, 200].includes(m.settings.scale)
      && ["left", "right", "above", "below"].includes(m.position))
    && monitors.reduce((sum, m) => sum + m.settings.width * m.settings.height, 0) <= 8192 * 4320;
}

/** 按实际像素等比缩放，先列本机的两个方向；正方形不重复。 */
export function resolutionPresets(screen: ExtensionResolution) {
  const sizes: ExtensionResolution[] = [];
  for (const scale of [1, 3 / 4, 2 / 3, 1 / 2]) {
    const size = { width: Math.round(screen.width * scale), height: Math.round(screen.height * scale) };
    if (!validSize(size)) continue;
    sizes.push(oriented(size, true));
    if (size.width !== size.height) sizes.push(oriented(size, false));
  }
  return sizes;
}

export function followsScreen(draft: ResolutionDraft) {
  return draft.local ? draft.landscape === undefined : !!draft.followCustom;
}

/** 浏览器报告的是屏幕而非窗口的 CSS 像素，换算为设备像素。 */
export function screenResolution() {
  const scale = globalThis.devicePixelRatio || 1;
  const size = {
    width: Math.round((globalThis.screen?.width ?? 0) * scale),
    height: Math.round((globalThis.screen?.height ?? 0) * scale),
  };
  // 部分手机浏览器旋转后仍按设备的自然方向报告 screen.width/height。
  const type = globalThis.screen?.orientation?.type;
  return type ? oriented(size, type.startsWith("landscape")) : size;
}

export function extensionResolution(draft: ResolutionDraft, screen = screenResolution()) {
  if (!draft.local && (!/^\d+$/.test(draft.width) || !/^\d+$/.test(draft.height))) return null;
  const size = draft.local ? screen : { width: Number(draft.width), height: Number(draft.height) };
  if (!validSize(size)) return null;
  if (followsScreen(draft)) return oriented(size, screen.width > screen.height);
  return draft.local ? oriented(size, !!draft.landscape) : size;
}
