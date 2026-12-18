import assert from "node:assert/strict";
import fs from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { test } from "node:test";
import vm from "node:vm";

function loadStoreHarness(initial: Record<string, string> = {}) {
  const storage = new Map<string, string>(Object.entries(initial));
  const localStorage = {
    getItem: (k: string) => storage.get(k) ?? null,
    setItem: (k: string, v: string) => storage.set(k, v),
  };
  const sandbox: any = {
    console,
    JSON,
    Set,
    Array,
    Math,
    localStorage,
    useCallback: (fn: unknown) => fn,
    useSyncExternalStore: () => null,
    fmtCode: (c: string) => c,
    api: { kind: "web" },
    decoderSupport: (web: string[]) => ({ decoders: web, webDecoders: web, nativeDecoders: [] }),
    ENHANCE_LEVELS: ["off", "low", "high"],
    SCROLL_STYLES: ["auto", "bar", "edge"],
    DEFAULT_PRESET: "balanced",
    overtimeDesk: "overtime.webp",
    noPeeking: "peeking.webp",
    coffeeCoder: "coffee.webp",
  };
  sandbox.globalThis = sandbox;
  for (const [file, exps] of [
    ["privacy.ts", ["PRIVACY_PRESETS", "DEFAULT_PRIVACY_PRESET", "DEFAULT_PRIVACY_MODE", "parsePrivacyPreset", "parsePreferredMode"]],
    [
      "store.ts",
      [
        "loadPrivacyMode",
        "loadPrivacyPreset",
        "loadAutoPrivacy",
        "loadHostMute",
        "loadRestoreAudioOnEnd",
        "loadLockOnEnd",
        "store",
      ],
    ],
  ] as const) {
    const source = fs
      .readFileSync(new URL(`../src/lib/${file}`, import.meta.url), "utf8")
      .replace(/^import[\s\S]*?from "[^"]+";\r?\n/gm, "");
    const js =
      stripTypeScriptTypes(source).replace(/\bexport\s+/g, "") +
      exps.map((e) => `\nglobalThis.${e} = ${e};`).join("");
    vm.runInNewContext(js, sandbox);
  }
  return { sandbox, storage };
}

test("安全设置默认值与 localStorage 持久化（含无效值回退）", () => {
  const { sandbox, storage } = loadStoreHarness();
  assert.equal(sandbox.loadPrivacyMode(), "overlay");
  assert.equal(sandbox.loadPrivacyPreset(), "black");
  assert.equal(sandbox.loadAutoPrivacy(), true);
  assert.equal(sandbox.loadHostMute(), true);
  assert.equal(sandbox.loadRestoreAudioOnEnd(), true);
  assert.equal(sandbox.loadLockOnEnd(), true);

  const st = sandbox.store;
  st.setPrivacyMode("displayOff");
  st.setPrivacyPreset("coffee_coder");
  st.setAutoPrivacy(false);
  st.setHostMute(false);
  st.setRestoreAudioOnEnd(false);
  st.setLockOnEnd(false);

  assert.equal(sandbox.loadPrivacyMode(), "displayOff");
  assert.equal(sandbox.loadPrivacyPreset(), "coffee_coder");
  assert.equal(sandbox.loadAutoPrivacy(), false);
  assert.equal(sandbox.loadHostMute(), false);
  assert.equal(sandbox.loadRestoreAudioOnEnd(), false);
  assert.equal(sandbox.loadLockOnEnd(), false);

  // 选 "off" 不篡改首选模式；无效值回退默认
  st.setPrivacyMode("off");
  assert.equal(sandbox.loadPrivacyMode(), "displayOff");
  storage.set("airhand.privacyMode", "unknown");
  storage.set("airhand.privacyPreset", "not_a_preset");
  assert.equal(sandbox.loadPrivacyMode(), "overlay");
  assert.equal(sandbox.loadPrivacyPreset(), "black");
});

test("桌面端注入的 __AIRHAND_SECURITY__ 优先于 localStorage（无效值安全回退）", () => {
  const { sandbox } = loadStoreHarness({
    "airhand.privacyMode": "displayOff",
    "airhand.privacyPreset": "black",
    "airhand.autoPrivacy": "0",
  });
  sandbox.__AIRHAND_SECURITY__ = {
    privacyMode: "overlay",
    privacyPreset: "ai_terminal",
    autoPrivacy: true,
    hostMute: false,
    restoreAudioOnEnd: false,
    lockOnEnd: false,
  };
  assert.equal(sandbox.loadPrivacyMode(), "overlay");
  assert.equal(sandbox.loadPrivacyPreset(), "ai_terminal");
  assert.equal(sandbox.loadAutoPrivacy(), true);
  assert.equal(sandbox.loadHostMute(), false);
  assert.equal(sandbox.loadRestoreAudioOnEnd(), false);
  assert.equal(sandbox.loadLockOnEnd(), false);

  // 无效注入回退默认，不被旧 localStorage 污染
  sandbox.__AIRHAND_SECURITY__ = {
    privacyMode: "off",
    privacyPreset: "unknown_theme",
  };
  assert.equal(sandbox.loadPrivacyMode(), "overlay");
  assert.equal(sandbox.loadPrivacyPreset(), "black");
});
