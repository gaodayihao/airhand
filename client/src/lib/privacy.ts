// 隐私屏保预设（被控端 Windows 的遮罩窗渲染它们，见 src-tauri/src/host/privacy_overlay/render.rs）。
// 6 套内置：前 3 套被控端用代码画（图库里用 CSS 卡片预览），后 3 套是插画（图库里用缩略图）。

import type { PrivacyMode } from "./api";
import overtimeDesk from "../assets/privacy/overtime_desk.webp";
import noPeeking from "../assets/privacy/no_peeking.webp";
import coffeeCoder from "../assets/privacy/coffee_coder.webp";

export const PRIVACY_PRESETS = ["black", "bsod", "ai_terminal", "overtime_desk", "no_peeking", "coffee_coder"] as const;
export type PrivacyPresetId = (typeof PRIVACY_PRESETS)[number];
export const DEFAULT_PRIVACY_PRESET: PrivacyPresetId = "black";

/** 防窥模式的选项（不启用在最前，默认首选隐私屏保） */
export const PRIVACY_MODES: PrivacyMode[] = ["off", "overlay", "displayOff"];
export const DEFAULT_PRIVACY_MODE: PrivacyMode = "overlay";

/** 插画预设的缩略图（480×270）；代码绘制的预设没有，由图库用 CSS 预览 */
export const PRESET_THUMBS: Partial<Record<PrivacyPresetId, string>> = {
  overtime_desk: overtimeDesk,
  no_peeking: noPeeking,
  coffee_coder: coffeeCoder,
};

/** 不认识的预设（存储被改坏、版本不同）回到纯黑 */
export function parsePrivacyPreset(v: unknown): PrivacyPresetId {
  return PRIVACY_PRESETS.find((p) => p === v) ?? DEFAULT_PRIVACY_PRESET;
}

/** 不认识的模式回到默认的隐私屏保；`off` 不能当首选模式存（关掉自动开启用 autoPrivacy） */
export function parsePreferredMode(v: unknown): PrivacyMode {
  return v === "displayOff" ? "displayOff" : DEFAULT_PRIVACY_MODE;
}
