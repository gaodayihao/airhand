import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { deviceOsKind, sortDevicesWithPins, togglePinnedCode } from "../src/lib/home-prefs.ts";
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
});
