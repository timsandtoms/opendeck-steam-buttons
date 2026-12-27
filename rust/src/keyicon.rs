//! Builds a key icon in the plugin itself (no property inspector involved), for buttons whose
//! game changes on its own, like Launch Recent.
//!
//! Matches the inspector's built-in styles (ui/launch.js, compose()):
//!   cover - cover art cropped to a square, favouring the top of tall art
//!   fit   - the whole picture, letterboxed on black
//!   icon  - the small game icon (letterboxed when it is tiny)
//!
//! JPEG and PNG artwork is decoded and scaled here and sent as a 144 x 144 JPEG. Any other picture
//! (e.g. a WebP picked as custom artwork in Steam, or a damaged file that a browser still shows) is
//! wrapped in an SVG that the host scales.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

use crate::pricefont;

pub const SIZE: usize = 144;
const QUALITY: u8 = 90;
const MAX_PIXELS: u64 = 40_000_000; // refuse absurdly large pictures

/// A picture flattened onto black.
pub struct Rgb {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

/// `Math.round`.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// Decodes a PNG or JPEG and flattens it onto black. None if it can't be read.
pub fn decode(buf: &[u8]) -> Option<Rgb> {
    // A bug in a decoder must not take the key down with it.
    std::panic::catch_unwind(|| try_decode(buf)).ok().flatten()
}

fn try_decode(buf: &[u8]) -> Option<Rgb> {
    let format = if buf.len() > 8 && buf[0] == 0x89 && &buf[1..4] == b"PNG" {
        image::ImageFormat::Png
    } else if buf.len() > 3 && buf[0] == 0xff && buf[1] == 0xd8 {
        image::ImageFormat::Jpeg
    } else {
        return None;
    };
    let reader = image::ImageReader::with_format(std::io::Cursor::new(buf), format);
    let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(buf), format).into_dimensions().ok()?;
    if w == 0 || h == 0 || w as u64 * h as u64 > MAX_PIXELS {
        return None;
    }
    let img = reader.decode().ok()?.to_rgba8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    let rgba = img.into_raw();
    let mut rgb = vec![0u8; w * h * 3];
    for (px, out) in rgba.chunks_exact(4).zip(rgb.chunks_exact_mut(3)) {
        let a = px[3] as u32;
        out[0] = ((px[0] as u32 * a + 127) / 255) as u8;
        out[1] = ((px[1] as u32 * a + 127) / 255) as u8;
        out[2] = ((px[2] as u32 * a + 127) / 255) as u8;
    }
    Some(Rgb { w, h, rgb })
}

struct Tap {
    idx: Vec<usize>,
    w: Vec<f64>,
}

/// Filter taps for scaling the source span [start, start + len) onto n output pixels: a tent
/// filter, widened when shrinking so every source pixel counts (an area average).
fn taps(start: f64, len: f64, size: usize, n: usize) -> Vec<Tap> {
    let scale = len / n as f64;
    let support = scale.max(1.0);
    let clamp = |j: f64| (j.max(0.0) as usize).min(size - 1);
    (0..n)
        .map(|i| {
            let center = start + (i as f64 + 0.5) * scale - 0.5;
            let lo = (center - support).ceil() as i64;
            let hi = (center - 0.0 + support).floor() as i64;
            let mut idx = Vec::new();
            let mut w = Vec::new();
            let mut sum = 0.0;
            for j in lo..=hi {
                let wt = 1.0 - (j as f64 - center).abs() / support;
                if wt <= 0.0 {
                    continue;
                }
                idx.push(clamp(j as f64));
                w.push(wt);
                sum += wt;
            }
            if sum == 0.0 {
                idx.push(clamp(js_round(center)));
                w.push(1.0);
                sum = 1.0;
            }
            Tap { idx, w: w.into_iter().map(|x| x / sum).collect() }
        })
        .collect()
}

/// Scales the region (sx, sy, sw, sh) of img to dw x dh.
fn resample(img: &Rgb, sx: f64, sy: f64, sw: f64, sh: f64, dw: usize, dh: usize) -> Vec<u8> {
    let xt = taps(sx, sw, img.w, dw);
    let yt = taps(sy, sh, img.h, dh);
    let mut rows: std::collections::HashMap<usize, Vec<f32>> = std::collections::HashMap::new();
    let mut out = vec![0u8; dw * dh * 3];
    for (y, t) in yt.iter().enumerate() {
        for &sy in &t.idx {
            rows.entry(sy).or_insert_with(|| {
                let base = sy * img.w * 3;
                let mut r = vec![0f32; dw * 3];
                for (x, tx) in xt.iter().enumerate() {
                    let (mut rr, mut gg, mut bb) = (0f64, 0f64, 0f64);
                    for (k, &ix) in tx.idx.iter().enumerate() {
                        let p = base + ix * 3;
                        let wt = tx.w[k];
                        rr += img.rgb[p] as f64 * wt;
                        gg += img.rgb[p + 1] as f64 * wt;
                        bb += img.rgb[p + 2] as f64 * wt;
                    }
                    r[x * 3] = rr as f32;
                    r[x * 3 + 1] = gg as f32;
                    r[x * 3 + 2] = bb as f32;
                }
                r
            });
        }
        for x in 0..dw * 3 {
            let mut v = 0f64;
            for (k, sy) in t.idx.iter().enumerate() {
                v += rows[sy][x] as f64 * t.w[k];
            }
            out[y * dw * 3 + x] = if v < 0.0 { 0 } else if v > 255.0 { 255 } else { js_round(v) as u8 };
        }
    }
    out
}

/// RGB pixels as a JPEG data URL.
pub fn to_jpeg_data_url(rgb: &[u8], w: usize, h: usize) -> String {
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY);
    if enc.encode(rgb, w as u32, h as u32, image::ExtendedColorType::Rgb8).is_err() {
        return String::new();
    }
    format!("data:image/jpeg;base64,{}", B64.encode(out))
}

/// For pictures we can't decode: let the host scale them inside an SVG.
fn svg_fallback(buf: &[u8], mime: &str, style: &str) -> String {
    let aspect = if style == "cover" { "xMidYMid slice" } else { "xMidYMid meet" };
    let href = format!("data:{mime};base64,{}", B64.encode(buf));
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{SIZE}\" height=\"{SIZE}\">\
<rect width=\"100%\" height=\"100%\" fill=\"#000\"/>\
<image width=\"{SIZE}\" height=\"{SIZE}\" preserveAspectRatio=\"{aspect}\" href=\"{href}\" xlink:href=\"{href}\"/></svg>"
    );
    format!("data:image/svg+xml;base64,{}", B64.encode(svg))
}

/// True if the first bytes are those of a picture that web views can show.
fn is_picture(buf: &[u8]) -> bool {
    let starts = |s: &[u8]| buf.starts_with(s);
    starts(&[0x89, 0x50, 0x4e, 0x47]) // PNG
        || starts(&[0xff, 0xd8]) // JPEG
        || starts(b"GIF8")
        || starts(b"BM")
        || starts(&[0, 0, 1, 0]) // ICO
        || (starts(b"RIFF") && buf.get(8..12) == Some(b"WEBP"))
}

/// A data URL for setImage from artwork bytes, in the given style ("cover", "fit" or "icon").
pub fn make_key_icon(buf: &[u8], mime: &str, style: &str) -> Option<String> {
    let Some(img) = decode(buf) else {
        return is_picture(buf).then(|| svg_fallback(buf, mime, style));
    };
    let s = SIZE;
    let small = img.w.max(img.h) <= 128;
    if style == "fit" || (style == "icon" && small) {
        let k = (s as f64 / img.w as f64).min(s as f64 / img.h as f64);
        let dw = (js_round(img.w as f64 * k) as usize).max(1);
        let dh = (js_round(img.h as f64 * k) as usize).max(1);
        let part = resample(&img, 0.0, 0.0, img.w as f64, img.h as f64, dw, dh);
        let mut out = vec![0u8; s * s * 3]; // black
        let ox = (s - dw.min(s)) / 2;
        let oy = (s - dh.min(s)) / 2;
        for y in 0..dh.min(s) {
            let row = &part[y * dw * 3..(y + 1) * dw * 3];
            let at = ((oy + y) * s + ox) * 3;
            let n = row.len().min(out.len() - at);
            out[at..at + n].copy_from_slice(&row[..n]);
        }
        return Some(to_jpeg_data_url(&out, s, s));
    }
    let side = img.w.min(img.h) as f64;
    let sx = (img.w as f64 - side) / 2.0;
    let sy = (img.h as f64 - side) * 0.25; // favour the top of tall cover art, where the title usually sits
    Some(to_jpeg_data_url(&resample(&img, sx, sy, side, side, s, s), s, s))
}

// ------------------------------------------------------------ price badge

struct Font {
    px: Vec<u8>,
    glyphs: std::collections::HashMap<char, (usize, usize)>,
}

fn font() -> &'static Font {
    static FONT: std::sync::OnceLock<Font> = std::sync::OnceLock::new();
    FONT.get_or_init(|| Font {
        px: miniz_oxide::inflate::decompress_to_vec_zlib(pricefont::ATLAS).unwrap_or_default(),
        glyphs: pricefont::GLYPHS.iter().map(|&(c, x, w)| (c, (x, w))).collect(),
    })
}

/// One line of a badge.
pub struct BadgeLine {
    pub text: String,
    pub color: [u8; 3],
}

pub const WHITE: [u8; 3] = [255, 255, 255];

/// Draws small labels (prices) in a dark rounded box along the bottom of a key icon, one line
/// each, top to bottom. Gives back a JPEG data URL (the icon unchanged if it can't be read).
pub fn add_badge(icon_url: &str, lines: &[BadgeLine]) -> String {
    let f = font();
    let lines: Vec<(&[u8; 3], String)> = lines.iter().map(|l| (&l.color, l.text.trim().to_string())).filter(|l| !l.1.is_empty()).collect();
    let data = icon_url.strip_prefix("data:image/jpeg;base64,").or_else(|| icon_url.strip_prefix("data:image/png;base64,"));
    let (Some(data), false) = (data, lines.is_empty()) else { return icon_url.to_string() };
    let Ok(bytes) = B64.decode(data) else { return icon_url.to_string() };
    let Some(mut img) = decode(&bytes) else { return icon_url.to_string() };
    if f.px.len() < pricefont::WIDTH * pricefont::HEIGHT {
        return icon_url.to_string();
    }
    let width_of = |cs: &[char]| cs.iter().map(|c| f.glyphs[c].1).sum::<usize>() as i64;
    let max_w = img.w as i64 - 16;
    let mut laid: Vec<(Vec<char>, i64, [u8; 3])> = Vec::new();
    for (color, text) in &lines {
        let mut chars: Vec<char> = text.chars().filter(|c| f.glyphs.contains_key(c)).collect();
        while chars.len() > 1 && width_of(&chars) > max_w {
            chars.pop();
        }
        let w = width_of(&chars);
        laid.push((chars, w, **color));
    }
    let tw = laid.iter().map(|l| l.1).max().unwrap_or(0);
    let line_h = pricefont::HEIGHT as i64 - 2;
    let (iw, ih) = (img.w as i64, img.h as i64);
    let box_w = (iw - 4).min(tw + 12);
    let box_h = line_h * laid.len() as i64 + 6;
    let bx = js_round((iw - box_w) as f64 / 2.0) as i64;
    let by = ih - box_h - 4;
    let r = 6i64;
    let rgb = &mut img.rgb;
    let px_at = |x: i64, y: i64| -> Option<usize> {
        (x >= 0 && y >= 0 && x < iw && y < ih).then(|| ((y * iw + x) * 3) as usize)
    };
    // box: 80% black, rounded corners
    for y in 0..box_h {
        for x in 0..box_w {
            let cx = if x < r { r - x } else if x >= box_w - r { x - (box_w - r - 1) } else { 0 };
            let cy = if y < r { r - y } else if y >= box_h - r { y - (box_h - r - 1) } else { 0 };
            if cx != 0 && cy != 0 && cx * cx + cy * cy > r * r {
                continue;
            }
            if let Some(p) = px_at(bx + x, by + y) {
                for c in 0..3 {
                    rgb[p + c] = (rgb[p + c] as f64 * 0.2) as u8;
                }
            }
        }
    }
    // the lines, each centred, in its colour
    for (li, (chars, lw, color)) in laid.iter().enumerate() {
        let mut tx = bx + js_round((box_w - lw) as f64 / 2.0) as i64;
        let ty = by + 3 + li as i64 * line_h - 1;
        for ch in chars {
            let (gx, gw) = f.glyphs[ch];
            for y in 0..pricefont::HEIGHT as i64 {
                for x in 0..gw as i64 {
                    let a = f.px[y as usize * pricefont::WIDTH + gx + x as usize] as f64 / 255.0;
                    if a == 0.0 {
                        continue;
                    }
                    let (px, py) = (tx + x, ty + y);
                    if px < 0 || px >= iw || py < by || py >= by + box_h || py >= ih {
                        continue;
                    }
                    let Some(p) = px_at(px, py) else { continue };
                    for c in 0..3 {
                        let v = rgb[p + c] as f64;
                        rgb[p + c] = (v + (color[c] as f64 - v) * a) as u8;
                    }
                }
            }
            tx += gw as i64;
        }
    }
    to_jpeg_data_url(&img.rgb, img.w, img.h)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A PNG of the given size, filled by `f(x, y) -> rgba`.
    pub fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba(f(x, y)));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    pub fn decode_url(url: &str) -> Rgb {
        let data = url.split(',').nth(1).unwrap();
        decode(&B64.decode(data).unwrap()).unwrap()
    }

    fn px(img: &Rgb, x: usize, y: usize) -> [u8; 3] {
        let p = (y * img.w + x) * 3;
        [img.rgb[p], img.rgb[p + 1], img.rgb[p + 2]]
    }

    fn near(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter().zip(b.iter()).all(|(x, y)| (*x as i32 - *y as i32).abs() < 40)
    }

    #[test]
    fn cover_crops_tall_art_near_the_top() {
        // 600x900: red top quarter, green below
        let art = png(600, 900, |_, y| if y < 150 { [255, 0, 0, 255] } else { [0, 255, 0, 255] });
        let url = make_key_icon(&art, "image/png", "cover").unwrap();
        assert!(url.starts_with("data:image/jpeg;base64,"));
        let img = decode_url(&url);
        assert_eq!((img.w, img.h), (144, 144));
        // the crop starts at y = 75: the top of the key is red, the bottom green
        assert!(near(px(&img, 72, 5), [255, 0, 0]));
        assert!(near(px(&img, 72, 140), [0, 255, 0]));
    }

    #[test]
    fn fit_letterboxes_and_tiny_icons_are_not_cropped() {
        let art = png(288, 144, |_, _| [255, 255, 255, 255]);
        let img = decode_url(&make_key_icon(&art, "image/png", "fit").unwrap());
        assert!(near(px(&img, 72, 5), [0, 0, 0]));
        assert!(near(px(&img, 72, 72), [255, 255, 255]));
        let icon = png(32, 16, |_, _| [255, 255, 255, 255]);
        let img = decode_url(&make_key_icon(&icon, "image/png", "icon").unwrap());
        assert!(near(px(&img, 72, 10), [0, 0, 0]));
        assert!(near(px(&img, 2, 72), [255, 255, 255]));
    }

    #[test]
    fn jpeg_transparency_and_unknown_formats() {
        let t = png(10, 10, |_, _| [255, 255, 255, 0]);
        let img = decode_url(&make_key_icon(&t, "image/png", "cover").unwrap());
        assert!(near(px(&img, 72, 72), [0, 0, 0]));
        let jpg = to_jpeg_data_url(&vec![200u8; 30 * 30 * 3], 30, 30);
        let bytes = B64.decode(jpg.split(',').nth(1).unwrap()).unwrap();
        assert!(make_key_icon(&bytes, "image/jpeg", "cover").is_some());
        let webp = b"RIFF\0\0\0\0WEBPVP8 junk".to_vec();
        assert!(make_key_icon(&webp, "image/webp", "cover").unwrap().starts_with("data:image/svg+xml;base64,"));
        assert!(make_key_icon(b"nonsense", "image/jpeg", "cover").is_none());
        assert!(make_key_icon(b"", "image/jpeg", "cover").is_none());
    }

    #[test]
    fn a_damaged_picture_is_left_to_the_host_instead_of_giving_no_icon() {
        // Browsers show as much as there is of a PNG that breaks off halfway; our decoder gives up.
        let mut art = png(60, 90, |x, y| [x as u8, y as u8, (x * y) as u8, 255]);
        art.truncate(art.len() / 2);
        assert!(decode(&art).is_none());
        let url = make_key_icon(&art, "image/png", "cover").unwrap();
        assert!(url.starts_with("data:image/svg+xml;base64,"));
    }

    #[test]
    fn price_badges_draw_one_or_two_lines() {
        let icon = to_jpeg_data_url(&vec![255u8; 144 * 144 * 3], 144, 144);
        let one = decode_url(&add_badge(&icon, &[BadgeLine { text: "$9.99".into(), color: WHITE }]));
        assert!(px(&one, 72, 10)[0] > 200); // untouched above the box
        assert!(px(&one, 41, 125)[0] < 100); // darkened box
        let two = decode_url(&add_badge(
            &icon,
            &[BadgeLine { text: "$4.99".into(), color: [164, 208, 7] }, BadgeLine { text: "$9.99".into(), color: WHITE }],
        ));
        assert!(px(&two, 41, 100)[0] < 100); // a taller box
        assert!(px(&one, 41, 100)[0] > 200);
        assert_eq!(add_badge("not a picture", &[BadgeLine { text: "x".into(), color: WHITE }]), "not a picture");
        assert_eq!(add_badge(&icon, &[]), icon);
    }
}
