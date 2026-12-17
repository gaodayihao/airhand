import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { deviceOsKind, loadThumbStyle, saveThumbStyle, sortDevicesWithPins, togglePinnedCode } from "../src/lib/home-prefs.ts";
import type { SavedDevice } from "../src/lib/api.ts";

function dev(code: string, os: string, lastUsed: number): SavedDevice {
  return {
    code,
    alias: null,
    name: `dev-${code}`,
    os,
    resume: null,
    lastUsed,
    quality: null,
  };
}

describe("home-prefs", () => {
  it("togglePinnedCode adds and removes codes without duplicates", () => {
    let pins = togglePinnedCode([], "111222");
    assert.deepEqual(pins, ["111222"]);
    pins = togglePinnedCode(pins, "333444");
    assert.deepEqual(pins, ["333444", "111222"]);
    pins = togglePinnedCode(pins, "111222");
    assert.deepEqual(pins, ["333444"]);
  });

  it("sortDevicesWithPins keeps pinned devices first and preserves relative order", () => {
    const list = [
      dev("100001", "Windows 11", 300),
      dev("200002", "macOS", 200),
      dev("300003", "Android", 100),
    ];
    const sorted = sortDevicesWithPins(list, ["300003", "200002"]);
    assert.deepEqual(sorted.map((d) => d.code), ["200002", "300003", "100001"]);
  });

  it("deviceOsKind classifies common OS strings", () => {
    assert.equal(deviceOsKind("Windows 11"), "windows");
    assert.equal(deviceOsKind("macOS 15.2"), "macos");
    assert.equal(deviceOsKind("Android 15"), "android");
    assert.equal(deviceOsKind("iPadOS"), "ios");
    assert.equal(deviceOsKind("Ubuntu Linux"), "linux");
    assert.equal(deviceOsKind(""), "other");
  });

  it("loadThumbStyle and saveThumbStyle persist valid styles with painting default", () => {
    const prev = (globalThis as { localStorage?: Storage }).localStorage;
    const prevInjected = (globalThis as { __AIRHAND_THUMB_STYLE__?: unknown }).__AIRHAND_THUMB_STYLE__;
    const map = new Map<string, string>();
    (globalThis as { localStorage?: unknown }).localStorage = {
      getItem: (k: string) => map.get(k) ?? null,
      setItem: (k: string, v: string) => void map.set(k, v),
    };
    try {
      delete (globalThis as { __AIRHAND_THUMB_STYLE__?: unknown }).__AIRHAND_THUMB_STYLE__;
      assert.equal(loadThumbStyle(), "painting");
      saveThumbStyle("frosted");
      assert.equal(loadThumbStyle(), "frosted");
      saveThumbStyle("original");
      assert.equal(loadThumbStyle(), "original");
      map.set("airhand.thumbStyle", "unknown-value");
      assert.equal(loadThumbStyle(), "painting");

      // Desktop WebView injected value takes precedence over localStorage
      (globalThis as { __AIRHAND_THUMB_STYLE__?: unknown }).__AIRHAND_THUMB_STYLE__ = "frosted";
      assert.equal(loadThumbStyle(), "frosted");
    } finally {
      (globalThis as { localStorage?: Storage }).localStorage = prev;
      if (prevInjected === undefined) {
        delete (globalThis as { __AIRHAND_THUMB_STYLE__?: unknown }).__AIRHAND_THUMB_STYLE__;
      } else {
        (globalThis as { __AIRHAND_THUMB_STYLE__?: unknown }).__AIRHAND_THUMB_STYLE__ = prevInjected;
      }
    }
  });
});
