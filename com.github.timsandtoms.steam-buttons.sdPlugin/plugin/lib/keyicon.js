'use strict';
/*
 * Builds a key icon in the plugin itself (no property inspector involved), for buttons whose
 * game changes on its own, like Launch Recent.
 *
 * Matches the inspector's built-in styles (ui/launch.js, compose()):
 *   cover - cover art cropped to a square, favouring the top of tall art
 *   fit   - the whole picture, letterboxed on black
 *   icon  - the small game icon (letterboxed when it is tiny)
 *
 * JPEG and PNG artwork is decoded and scaled here and sent as a 144 x 144 JPEG. Anything else
 * (e.g. a WebP picked as custom artwork in Steam) is wrapped in an SVG that the host scales.
 */
const jpeg = require('jpeg-js');
const { PNG } = require('pngjs');

const SIZE = 144;
const QUALITY = 90;
const MAX_PIXELS = 40e6; // refuse absurdly large pictures

/** @returns {{w: number, h: number, rgb: Uint8Array} | null} the picture flattened onto black */
function decode(buf) {
  let w, h, rgba;
  try {
    if (buf.length > 8 && buf[0] === 0x89 && buf.toString('ascii', 1, 4) === 'PNG') {
      const png = PNG.sync.read(buf);
      w = png.width; h = png.height; rgba = png.data;
    } else if (buf.length > 3 && buf[0] === 0xff && buf[1] === 0xd8) {
      const img = jpeg.decode(buf, { useTArray: true, formatAsRGBA: true, maxMemoryUsageInMB: 512, maxResolutionInMP: 100 });
      w = img.width; h = img.height; rgba = img.data;
    } else {
      return null;
    }
  } catch (e) { return null; }
  if (!(w > 0 && h > 0) || w * h > MAX_PIXELS) return null;
  const rgb = new Uint8Array(w * h * 3);
  for (let i = 0, j = 0; i < w * h * 4; i += 4, j += 3) {
    const a = rgba[i + 3];
    rgb[j] = (rgba[i] * a + 127) / 255;
    rgb[j + 1] = (rgba[i + 1] * a + 127) / 255;
    rgb[j + 2] = (rgba[i + 2] * a + 127) / 255;
  }
  return { w, h, rgb };
}

/**
 * Filter taps for scaling the source span [start, start + len) onto n output pixels: a tent
 * filter, widened when shrinking so every source pixel counts (an area average).
 */
function taps(start, len, size, n) {
  const scale = len / n;
  const support = Math.max(1, scale);
  const out = [];
  for (let i = 0; i < n; i++) {
    const center = start + (i + 0.5) * scale - 0.5;
    const lo = Math.ceil(center - support), hi = Math.floor(center + support);
    const idx = [], w = [];
    let sum = 0;
    for (let j = lo; j <= hi; j++) {
      const wt = 1 - Math.abs(j - center) / support;
      if (wt <= 0) continue;
      idx.push(Math.min(size - 1, Math.max(0, j)));
      w.push(wt);
      sum += wt;
    }
    if (!sum) { idx.push(Math.min(size - 1, Math.max(0, Math.round(center)))); w.push(1); sum = 1; }
    out.push({ idx, w: w.map((x) => x / sum) });
  }
  return out;
}

/** Scales the region (sx, sy, sw, sh) of img to dw x dh. */
function resample(img, sx, sy, sw, sh, dw, dh) {
  const xt = taps(sx, sw, img.w, dw);
  const yt = taps(sy, sh, img.h, dh);
  const rows = new Map(); // source row -> that row scaled horizontally (Float32, dw * 3)
  const rowOf = (y) => {
    let r = rows.get(y);
    if (r) return r;
    r = new Float32Array(dw * 3);
    const base = y * img.w * 3;
    for (let x = 0; x < dw; x++) {
      const t = xt[x];
      let R = 0, G = 0, B = 0;
      for (let k = 0; k < t.idx.length; k++) {
        const p = base + t.idx[k] * 3, wt = t.w[k];
        R += img.rgb[p] * wt; G += img.rgb[p + 1] * wt; B += img.rgb[p + 2] * wt;
      }
      r[x * 3] = R; r[x * 3 + 1] = G; r[x * 3 + 2] = B;
    }
    rows.set(y, r);
    return r;
  };
  const out = new Uint8Array(dw * dh * 3);
  for (let y = 0; y < dh; y++) {
    const t = yt[y];
    const srcRows = t.idx.map(rowOf);
    for (let x = 0; x < dw * 3; x++) {
      let v = 0;
      for (let k = 0; k < srcRows.length; k++) v += srcRows[k][x] * t.w[k];
      out[y * dw * 3 + x] = v < 0 ? 0 : v > 255 ? 255 : Math.round(v);
    }
  }
  return out;
}

function toJpegDataUrl(rgb, w, h) {
  const rgba = Buffer.alloc(w * h * 4);
  for (let i = 0, j = 0; j < w * h * 3; i += 4, j += 3) {
    rgba[i] = rgb[j]; rgba[i + 1] = rgb[j + 1]; rgba[i + 2] = rgb[j + 2]; rgba[i + 3] = 255;
  }
  const enc = jpeg.encode({ data: rgba, width: w, height: h }, QUALITY);
  return 'data:image/jpeg;base64,' + Buffer.from(enc.data).toString('base64');
}

/** For pictures we can't decode: let the host scale them inside an SVG. */
function svgFallback(buf, mime, style) {
  const aspect = style === 'cover' ? 'xMidYMid slice' : 'xMidYMid meet';
  const href = 'data:' + mime + ';base64,' + buf.toString('base64');
  const svg = '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="' + SIZE + '" height="' + SIZE + '">' +
    '<rect width="100%" height="100%" fill="#000"/>' +
    '<image width="' + SIZE + '" height="' + SIZE + '" preserveAspectRatio="' + aspect + '" href="' + href + '" xlink:href="' + href + '"/></svg>';
  return 'data:image/svg+xml;base64,' + Buffer.from(svg).toString('base64');
}

/**
 * @param {Buffer} buf the artwork file
 * @param {string} mime its type (used only for the SVG fallback)
 * @param {'cover'|'fit'|'icon'} style
 * @returns {string|null} a data URL for setImage
 */
function makeKeyIcon(buf, mime, style) {
  if (!buf || !buf.length) return null;
  const img = decode(buf);
  if (!img) return /^image\/(webp|gif|bmp|x-icon)$/.test(mime || '') ? svgFallback(buf, mime, style) : null;
  const S = SIZE;
  const small = Math.max(img.w, img.h) <= 128;
  if (style === 'fit' || (style === 'icon' && small)) {
    const k = Math.min(S / img.w, S / img.h);
    const dw = Math.max(1, Math.round(img.w * k)), dh = Math.max(1, Math.round(img.h * k));
    const part = resample(img, 0, 0, img.w, img.h, dw, dh);
    const out = new Uint8Array(S * S * 3); // black
    const ox = Math.floor((S - dw) / 2), oy = Math.floor((S - dh) / 2);
    for (let y = 0; y < dh; y++) out.set(part.subarray(y * dw * 3, (y + 1) * dw * 3), ((oy + y) * S + ox) * 3);
    return toJpegDataUrl(out, S, S);
  }
  const side = Math.min(img.w, img.h);
  const sx = (img.w - side) / 2;
  const sy = (img.h - side) * 0.25; // favour the top of tall cover art, where the title usually sits
  return toJpegDataUrl(resample(img, sx, sy, side, side, S, S), S, S);
}

// ------------------------------------------------------------ price badge

let font = null;
function loadFont() {
  if (font) return font;
  const f = require('./pricefont.js');
  font = { w: f.WIDTH, h: f.HEIGHT, glyphs: f.glyphs, px: require('zlib').inflateSync(Buffer.from(f.atlas, 'base64')) };
  return font;
}

const WHITE = [255, 255, 255];

/**
 * Draws small labels (prices) in a dark rounded box along the bottom of a key icon, one line
 * each, top to bottom.
 * @param {string} iconUrl a JPEG or PNG data URL (normally 144 x 144)
 * @param {string|{text: string, color?: number[]}[]} lines one text, or lines with an RGB colour
 * @returns {string} a JPEG data URL (the icon unchanged if it can't be read)
 */
function addBadge(iconUrl, lines) {
  const m = /^data:image\/(jpeg|png);base64,(.+)$/.exec(String(iconUrl || ''));
  if (!Array.isArray(lines)) lines = [{ text: lines }];
  lines = lines.map((l) => ({ text: String((l && l.text) || '').trim(), color: (l && l.color) || WHITE })).filter((l) => l.text);
  if (!m || !lines.length) return iconUrl;
  const img = decode(Buffer.from(m[2], 'base64'));
  if (!img) return iconUrl;
  const f = loadFont();
  const widthOf = (cs) => cs.reduce((n, ch) => n + f.glyphs[ch][1], 0);
  const maxW = img.w - 16;
  for (const l of lines) {
    let chars = [...l.text].filter((ch) => f.glyphs[ch]);
    while (chars.length > 1 && widthOf(chars) > maxW) chars = chars.slice(0, -1);
    l.chars = chars;
    l.w = widthOf(chars);
  }
  const tw = Math.max(...lines.map((l) => l.w));
  const lineH = f.h - 2;
  const boxW = Math.min(img.w - 4, tw + 12), boxH = lineH * lines.length + 6;
  const bx = Math.round((img.w - boxW) / 2), by = img.h - boxH - 4;
  const r = 6;
  const rgb = img.rgb, W = img.w;
  // box: 80% black, rounded corners
  for (let y = 0; y < boxH; y++) {
    for (let x = 0; x < boxW; x++) {
      const cx = x < r ? r - x : x >= boxW - r ? x - (boxW - r - 1) : 0;
      const cy = y < r ? r - y : y >= boxH - r ? y - (boxH - r - 1) : 0;
      if (cx && cy && cx * cx + cy * cy > r * r) continue;
      const p = ((by + y) * W + bx + x) * 3;
      rgb[p] *= 0.2; rgb[p + 1] *= 0.2; rgb[p + 2] *= 0.2;
    }
  }
  // the lines, each centred, in its colour
  lines.forEach((l, li) => {
    let tx = bx + Math.round((boxW - l.w) / 2);
    const ty = by + 3 + li * lineH - 1;
    const [cr, cg, cb] = l.color;
    for (const ch of l.chars) {
      const [gx, gw] = f.glyphs[ch];
      for (let y = 0; y < f.h; y++) {
        for (let x = 0; x < gw; x++) {
          const a = f.px[y * f.w + gx + x] / 255;
          if (!a) continue;
          const px = tx + x, py = ty + y;
          if (px < 0 || px >= W || py < by || py >= by + boxH || py >= img.h) continue;
          const p = (py * W + px) * 3;
          rgb[p] += (cr - rgb[p]) * a; rgb[p + 1] += (cg - rgb[p + 1]) * a; rgb[p + 2] += (cb - rgb[p + 2]) * a;
        }
      }
      tx += gw;
    }
  });
  return toJpegDataUrl(rgb, img.w, img.h);
}

module.exports = { makeKeyIcon, addBadge, decode, SIZE };
