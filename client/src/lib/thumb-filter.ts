export type ThumbStyle = "painting" | "frosted" | "original";

export const THUMB_STYLES: readonly ThumbStyle[] = ["painting", "frosted", "original"];

export interface ThumbFilterOptions {
  /** Kuwahara quadrant radius for `"painting"` (default 5). */
  radius?: number;
  /** Max pixel displacement radius for `"frosted"` (default 4). */
  dispRadius?: number;
}

function reflectIndex(i: number, len: number): number {
  if (len <= 1) return 0;
  while (i < 0 || i >= len) {
    if (i < 0) i = -i;
    if (i >= len) i = 2 * len - 2 - i;
  }
  return i;
}

/** Edge-preserving 4-quadrant Kuwahara filter (writes RGB in-place, alpha = 255). */
function applyKuwahara(data: Uint8ClampedArray, w: number, h: number, radius: number): void {
  const pad = Math.max(1, Math.round(radius));
  const k = pad + 1;
  const area = k * k;
  const pw = w + 2 * pad;
  const ph = h + 2 * pad;
  const iw = pw + 1;
  const tableLen = iw * (ph + 1);

  const intR = new Uint32Array(tableLen);
  const intG = new Uint32Array(tableLen);
  const intB = new Uint32Array(tableLen);
  const intL = new Float64Array(tableLen);
  const intL2 = new Float64Array(tableLen);

  for (let py = 0; py < ph; py++) {
    const sy = reflectIndex(py - pad, h);
    const rowOffset = sy * w;
    let rowR = 0;
    let rowG = 0;
    let rowB = 0;
    let rowL = 0;
    let rowL2 = 0;
    let idx = (py + 1) * iw + 1;
    let above = py * iw + 1;

    for (let px = 0; px < pw; px++) {
      const sx = reflectIndex(px - pad, w);
      const p = (rowOffset + sx) * 4;
      const r = data[p];
      const g = data[p + 1];
      const b = data[p + 2];
      const lum = 0.299 * r + 0.587 * g + 0.114 * b;

      rowR += r;
      rowG += g;
      rowB += b;
      rowL += lum;
      rowL2 += lum * lum;

      intR[idx] = intR[above] + rowR;
      intG[idx] = intG[above] + rowG;
      intB[idx] = intB[above] + rowB;
      intL[idx] = intL[above] + rowL;
      intL2[idx] = intL2[above] + rowL2;
      idx++;
      above++;
    }
  }

  const invArea = 1 / area;
  const kStride = k * iw;
  const qOffsets = [
    0,
    pad,
    pad * iw,
    pad * iw + pad,
  ];

  for (let y = 0; y < h; y++) {
    const rowBase = y * iw;
    let outIdx = y * w * 4;
    for (let x = 0; x < w; x++) {
      const base = rowBase + x;
      let bestVar = Infinity;
      let bestQ = base;

      for (let q = 0; q < 4; q++) {
        const a = base + qOffsets[q];
        const b = a + k;
        const c = a + kStride;
        const d = c + k;
        const meanL = (intL[d] - intL[b] - intL[c] + intL[a]) * invArea;
        const meanL2 = (intL2[d] - intL2[b] - intL2[c] + intL2[a]) * invArea;
        const variance = meanL2 - meanL * meanL;
        if (variance < bestVar) {
          bestVar = variance;
          bestQ = a;
        }
      }

      const b = bestQ + k;
      const c = bestQ + kStride;
      const d = c + k;
      data[outIdx] = Math.round((intR[d] - intR[b] - intR[c] + intR[bestQ]) * invArea);
      data[outIdx + 1] = Math.round((intG[d] - intG[b] - intG[c] + intG[bestQ]) * invArea);
      data[outIdx + 2] = Math.round((intB[d] - intB[b] - intB[c] + intB[bestQ]) * invArea);
      data[outIdx + 3] = 255;
      outIdx += 4;
    }
  }
}

/** Deterministic integer hash mapped to [-1, 1]. */
function hashUnit(x: number, y: number, seed: number): number {
  let h = (Math.imul(x, 374761393) + Math.imul(y, 668265263) + Math.imul(seed, 1442695041)) | 0;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  h = (h ^ (h >>> 16)) >>> 0;
  return (h / 2147483647.5) - 1;
}

/** Deterministic frosted-glass displacement followed by light separable [1, 2, 1] / 4 softening. */
function applyFrosted(data: Uint8ClampedArray, w: number, h: number, dispRadius: number): void {
  const src = new Uint8ClampedArray(data);
  const tmp = new Uint8ClampedArray(data.length);
  const maxX = w - 1;
  const maxY = h - 1;

  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      let sx = x + hashUnit(x, y, 17) * dispRadius;
      let sy = y + hashUnit(x, y, 73) * dispRadius;
      if (sx < 0) sx = 0;
      else if (sx > maxX) sx = maxX;
      if (sy < 0) sy = 0;
      else if (sy > maxY) sy = maxY;

      const x0 = sx | 0;
      const y0 = sy | 0;
      const x1 = x0 < maxX ? x0 + 1 : maxX;
      const y1 = y0 < maxY ? y0 + 1 : maxY;
      const fx = sx - x0;
      const fy = sy - y0;
      const w00 = (1 - fx) * (1 - fy);
      const w10 = fx * (1 - fy);
      const w01 = (1 - fx) * fy;
      const w11 = fx * fy;

      const p00 = (y0 * w + x0) * 4;
      const p10 = (y0 * w + x1) * 4;
      const p01 = (y1 * w + x0) * 4;
      const p11 = (y1 * w + x1) * 4;
      const out = (y * w + x) * 4;

      tmp[out] = src[p00] * w00 + src[p10] * w10 + src[p01] * w01 + src[p11] * w11;
      tmp[out + 1] = src[p00 + 1] * w00 + src[p10 + 1] * w10 + src[p01 + 1] * w01 + src[p11 + 1] * w11;
      tmp[out + 2] = src[p00 + 2] * w00 + src[p10 + 2] * w10 + src[p01 + 2] * w01 + src[p11 + 2] * w11;
      tmp[out + 3] = 255;
    }
  }

  // Horizontal [1, 2, 1] / 4 pass (tmp -> src)
  for (let y = 0; y < h; y++) {
    const row = y * w;
    for (let x = 0; x < w; x++) {
      const xm = x > 0 ? x - 1 : 0;
      const xp = x < maxX ? x + 1 : maxX;
      const pm = (row + xm) * 4;
      const p0 = (row + x) * 4;
      const pp = (row + xp) * 4;
      src[p0] = (tmp[pm] + (tmp[p0] << 1) + tmp[pp]) >> 2;
      src[p0 + 1] = (tmp[pm + 1] + (tmp[p0 + 1] << 1) + tmp[pp + 1]) >> 2;
      src[p0 + 2] = (tmp[pm + 2] + (tmp[p0 + 2] << 1) + tmp[pp + 2]) >> 2;
    }
  }

  // Vertical [1, 2, 1] / 4 pass (src -> data)
  for (let y = 0; y < h; y++) {
    const ym = y > 0 ? y - 1 : 0;
    const yp = y < maxY ? y + 1 : maxY;
    const rm = ym * w;
    const r0 = y * w;
    const rp = yp * w;
    for (let x = 0; x < w; x++) {
      const pm = (rm + x) * 4;
      const p0 = (r0 + x) * 4;
      const pp = (rp + x) * 4;
      data[p0] = (src[pm] + (src[p0] << 1) + src[pp]) >> 2;
      data[p0 + 1] = (src[pm + 1] + (src[p0 + 1] << 1) + src[pp + 1]) >> 2;
      data[p0 + 2] = (src[pm + 2] + (src[p0 + 2] << 1) + src[pp + 2]) >> 2;
      data[p0 + 3] = 255;
    }
  }
}

/**
 * Apply privacy-preserving thumbnail filter in-place on RGBA pixel buffer.
 */
export function applyThumbFilter(
  data: Uint8ClampedArray,
  w: number,
  h: number,
  style: ThumbStyle,
  options?: ThumbFilterOptions,
): void {
  if (style === "original" || w <= 0 || h <= 0) return;
  if (style === "painting") {
    applyKuwahara(data, w, h, options?.radius ?? 5);
    return;
  }
  applyFrosted(data, w, h, options?.dispRadius ?? 4);
}
