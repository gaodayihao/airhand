import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { applyThumbFilter, THUMB_STYLES } from "../src/lib/thumb-filter.ts";

function makeCheckerboard(w: number, h: number): Uint8ClampedArray {
  const buf = new Uint8ClampedArray(w * h * 4);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const p = (y * w + x) * 4;
      const v = (x + y) % 2 === 0 ? 245 : 15;
      buf[p] = v;
      buf[p + 1] = v;
      buf[p + 2] = v;
      buf[p + 3] = 255;
    }
  }
  return buf;
}

describe("thumb-filter", () => {
  it("exposes painting, frosted, and original styles in order", () => {
    assert.deepEqual(THUMB_STYLES, ["painting", "frosted", "original"]);
  });

  it("original leaves pixels untouched", () => {
    const src = makeCheckerboard(24, 16);
    const copy = new Uint8ClampedArray(src);
    applyThumbFilter(copy, 24, 16, "original");
    assert.deepEqual(copy, src);
  });

  it("painting and frosted preserve solid colors and opaque alpha", () => {
    for (const style of ["painting", "frosted"] as const) {
      const buf = new Uint8ClampedArray(20 * 16 * 4);
      for (let i = 0; i < buf.length; i += 4) {
        buf[i] = 42;
        buf[i + 1] = 128;
        buf[i + 2] = 210;
        buf[i + 3] = 255;
      }
      applyThumbFilter(buf, 20, 16, style);
      for (let i = 0; i < buf.length; i += 4) {
        assert.equal(buf[i], 42);
        assert.equal(buf[i + 1], 128);
        assert.equal(buf[i + 2], 210);
        assert.equal(buf[i + 3], 255);
      }
    }
  });

  it("painting and frosted smooth/scramble high-frequency patterns deterministically", () => {
    const a = makeCheckerboard(32, 24);
    const b = new Uint8ClampedArray(a);
    applyThumbFilter(a, 32, 24, "painting", { radius: 3 });
    applyThumbFilter(b, 32, 24, "painting", { radius: 3 });
    assert.deepEqual(a, b);

    let diffCount = 0;
    const orig = makeCheckerboard(32, 24);
    for (let i = 0; i < a.length; i += 4) {
      if (a[i] !== orig[i]) diffCount++;
      assert.equal(a[i + 3], 255);
    }
    assert.ok(diffCount > 0);

    const f1 = makeCheckerboard(32, 24);
    const f2 = new Uint8ClampedArray(f1);
    applyThumbFilter(f1, 32, 24, "frosted");
    applyThumbFilter(f2, 32, 24, "frosted");
    assert.deepEqual(f1, f2);
    let frostedDiff = 0;
    for (let i = 0; i < f1.length; i += 4) {
      if (f1[i] !== orig[i]) frostedDiff++;
      assert.equal(f1[i + 3], 255);
    }
    assert.ok(frostedDiff > 0);
  });
});
