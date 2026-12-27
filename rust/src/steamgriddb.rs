//! SteamGridDB (https://www.steamgriddb.com) client.
//!
//! The API needs a key, which is free and belongs to the person using the plugin
//! (https://www.steamgriddb.com/profile/preferences/api). It lives in the plugin's global
//! settings and is sent with each request from the property inspector; it is never logged.
//!
//! Images are fetched here and handed to the inspector through the local image server,
//! because the inspector's web view can't be relied on to load them directly (and a canvas
//! needs same-origin-safe pixels to build the key icon).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use futures_util::FutureExt;
use futures_util::future::{LocalBoxFuture, Shared};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::http::{Http, HttpErr};
use crate::images::{Art, Lru};
use crate::js::{self, encode_uri_component};

const API_HOST: &str = "www.steamgriddb.com";
const API_BASE: &str = "/api/v2";
const USER_AGENT: &str = concat!("SteamButtons/", env!("CARGO_PKG_VERSION"), " (OpenDeck plugin)");

pub const ASSET_TYPES: [&str; 4] = ["grids", "heroes", "logos", "icons"];
const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;
const CACHE_BYTES: usize = 48 * 1024 * 1024;
const CACHE_ITEMS: usize = 300;

#[derive(Debug, Clone, PartialEq)]
pub struct SgdbError {
    pub code: String,
    pub message: String,
}

fn fail<T>(code: &str, message: impl Into<String>) -> Result<T, SgdbError> {
    Err(SgdbError { code: code.into(), message: message.into() })
}

/// Only artwork hosted by SteamGridDB may be fetched on the inspector's behalf.
pub fn allowed_image_url(raw: &str) -> Option<url::Url> {
    let u = url::Url::parse(raw).ok()?;
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    let host = u.host_str()?.to_ascii_lowercase();
    let ok = host == "steamgriddb.com" || host.ends_with(".steamgriddb.com") || (host == "s3.amazonaws.com" && u.path().starts_with("/steamgriddb/"));
    ok.then_some(u)
}

pub fn valid_key(key: &str) -> bool {
    let k = key.trim();
    (8..=128).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn to_str(v: Option<&Value>, max: usize) -> String {
    match v {
        Some(Value::String(s)) => s.chars().take(max).collect(),
        _ => String::new(),
    }
}

fn to_num(v: Option<&Value>) -> f64 {
    let n = js::number(v);
    if n.is_finite() { n } else { 0.0 }
}

fn num_json(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 { json!(n as i64) } else { json!(n) }
}

/// Keeps only what the inspector needs from one API image record.
pub fn clean_item(raw: &Value) -> Option<Value> {
    let o = raw.as_object()?;
    let url = allowed_image_url(&js::text(o.get("url")))?;
    let thumb = allowed_image_url(&js::text(o.get("thumb"))).unwrap_or_else(|| url.clone());
    Some(json!({
        "id": num_json(to_num(o.get("id"))),
        "url": url.to_string(),
        "thumb": thumb.to_string(),
        "width": num_json(to_num(o.get("width"))),
        "height": num_json(to_num(o.get("height"))),
        "style": to_str(o.get("style"), 40),
        "score": num_json(to_num(o.get("score"))),
        "upvotes": num_json(to_num(o.get("upvotes"))),
        "downvotes": num_json(to_num(o.get("downvotes"))),
        "nsfw": js::truthy(o.get("nsfw")),
        "humor": js::truthy(o.get("humor")),
        "author": to_str(o.get("author").and_then(|a| a.get("name")), 60),
    }))
}

/// What the inspector asks for in `assets`.
pub struct AssetQuery {
    pub game_id: Value,
    pub kind: String,
    pub styles: Value,
    pub dimensions: Value,
    pub page: Value,
    pub nsfw: bool,
    pub humor: bool,
}

type ImageJob = Shared<LocalBoxFuture<'static, Option<Rc<Art>>>>;

pub struct SteamGridDb {
    http: Rc<dyn Http>,
    cache: RefCell<Lru<Rc<Art>>>,
    cache_bytes: Cell<usize>,
    pending: RefCell<HashMap<String, ImageJob>>,
    slots: Semaphore,
}

impl SteamGridDb {
    pub fn new(http: Rc<dyn Http>) -> Rc<Self> {
        Rc::new(SteamGridDb {
            http,
            cache: RefCell::new(Lru::new()),
            cache_bytes: Cell::new(0),
            pending: RefCell::new(HashMap::new()),
            slots: Semaphore::new(6),
        })
    }

    async fn json_get(&self, key: &str, path_and_query: &str) -> Result<Option<Value>, SgdbError> {
        if !valid_key(key) {
            return fail("no_key", "Add your SteamGridDB API key first.");
        }
        let url = format!("https://{API_HOST}{API_BASE}{path_and_query}");
        let headers = [
            ("Authorization", format!("Bearer {}", key.trim())),
            ("Accept", "application/json".to_string()),
            ("User-Agent", USER_AGENT.to_string()),
        ];
        let res = match self.http.get(&url, &headers, 12000, 4 * 1024 * 1024).await {
            Ok(r) => r,
            Err(HttpErr::TooLarge) => return fail("too_large", "Response too large"),
            Err(HttpErr::Network(m)) => {
                return fail("network", if m == "timeout" { "Timed out talking to SteamGridDB".to_string() } else { m });
            }
        };
        if res.status == 401 || res.status == 403 {
            return fail("bad_key", "SteamGridDB rejected the API key.");
        }
        if res.status == 429 {
            return fail("rate_limited", "SteamGridDB is rate limiting requests. Try again in a moment.");
        }
        let body: Option<Value> = serde_json::from_slice(&res.body).ok();
        if res.status == 404 {
            return Ok(None);
        }
        let failed = body.as_ref().map(|b| b.get("success") == Some(&Value::Bool(false))).unwrap_or(true);
        if res.status != 200 || !js::truthy(body.as_ref()) || failed {
            let detail = body
                .as_ref()
                .and_then(|b| b.get("errors"))
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty())
                .map(|a| format!(": {}", a.iter().map(|e| js::text(Some(e))).collect::<Vec<_>>().join(", ")))
                .unwrap_or_default();
            return fail("api", format!("SteamGridDB error (HTTP {}){detail}", res.status));
        }
        Ok(body)
    }

    /// Games matching a name: [{ id, name, verified }].
    pub async fn search(&self, key: &str, term: &str) -> Result<Vec<Value>, SgdbError> {
        let t: String = term.trim().chars().take(100).collect();
        if t.is_empty() {
            return Ok(vec![]);
        }
        let body = self.json_get(key, &format!("/search/autocomplete/{}", encode_uri_component(&t))).await?;
        let list = body.as_ref().and_then(|b| b.get("data")).and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(list
            .iter()
            .take(15)
            .map(|g| (to_num(g.get("id")), to_str(g.get("name"), 120), js::truthy(g.get("verified"))))
            .filter(|(id, name, _)| *id > 0.0 && !name.is_empty())
            .map(|(id, name, verified)| json!({ "id": num_json(id), "name": name, "verified": verified }))
            .collect())
    }

    /// SteamGridDB's own game record for a Steam app id, or None when it has none.
    pub async fn game_for_steam_app(&self, key: &str, appid: &str) -> Result<Option<Value>, SgdbError> {
        if !js::is_digits(appid, 1, 10) {
            return Ok(None);
        }
        let body = self.json_get(key, &format!("/games/steam/{appid}")).await?;
        let Some(data) = body.as_ref().and_then(|b| b.get("data")).filter(|d| js::truthy(Some(d))) else { return Ok(None) };
        let id = to_num(data.get("id"));
        Ok((id > 0.0).then(|| json!({ "id": num_json(id), "name": to_str(data.get("name"), 120) })))
    }

    /// One page of artwork for a game: { page, total, hasMore, items }.
    pub async fn assets(&self, key: &str, q: &AssetQuery) -> Result<Value, SgdbError> {
        if !ASSET_TYPES.contains(&q.kind.as_str()) {
            return fail("api", "Unknown artwork type.");
        }
        let game_id = to_num(Some(&q.game_id));
        if game_id <= 0.0 {
            return fail("api", "No game selected.");
        }
        let safe = |list: &Value| -> Vec<String> {
            list.as_array()
                .map(|a| a.iter().map(|v| js::text(Some(v)).to_string()).collect::<Vec<_>>())
                .unwrap_or_default()
                .into_iter()
                .filter(|s| (1..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
                .take(12)
                .collect()
        };
        let page = to_num(Some(&q.page)).floor().clamp(0.0, 500.0) as i64;
        let mut params = Vec::new();
        let styles = safe(&q.styles);
        let dims = safe(&q.dimensions);
        if !styles.is_empty() {
            params.push(format!("styles={}", styles.join(",")));
        }
        if !dims.is_empty() {
            params.push(format!("dimensions={}", dims.join(",")));
        }
        // Still images only: a key icon is a single frame.
        params.push("types=static".into());
        params.push(format!("nsfw={}", if q.nsfw { "any" } else { "false" }));
        params.push(format!("humor={}", if q.humor { "any" } else { "false" }));
        params.push("epilepsy=false".into());
        if page != 0 {
            params.push(format!("page={page}"));
        }
        let body = self.json_get(key, &format!("/{}/game/{}?{}", q.kind, js::num_text(game_id), params.join("&"))).await?;
        let raw = body.as_ref().and_then(|b| b.get("data")).and_then(Value::as_array).cloned().unwrap_or_default();
        let items: Vec<Value> = raw.iter().filter_map(clean_item).collect();
        let limit = {
            let l = to_num(body.as_ref().and_then(|b| b.get("limit")));
            if l != 0.0 { l } else { 50.0 }
        };
        let total = to_num(body.as_ref().and_then(|b| b.get("total")));
        let has_more = if total != 0.0 { (page as f64 + 1.0) * limit < total } else { raw.len() as f64 >= limit };
        Ok(json!({ "page": page, "total": num_json(total), "hasMore": has_more, "items": items }))
    }

    fn remember(&self, url: &str, value: Rc<Art>) {
        let mut cache = self.cache.borrow_mut();
        if let Some(old) = cache.remove(url) {
            self.cache_bytes.set(self.cache_bytes.get() - old.data.len());
        }
        self.cache_bytes.set(self.cache_bytes.get() + value.data.len());
        cache.insert(url.to_string(), value);
        while cache.len() > CACHE_ITEMS || self.cache_bytes.get() > CACHE_BYTES {
            let Some((_, oldest)) = cache.pop_oldest() else { break };
            self.cache_bytes.set(self.cache_bytes.get() - oldest.data.len());
        }
    }

    /// An image from SteamGridDB (None for anything not fetchable).
    pub fn fetch_image(self: &Rc<Self>, raw_url: &str) -> LocalBoxFuture<'static, Option<Rc<Art>>> {
        let Some(u) = allowed_image_url(raw_url) else { return async { None }.boxed_local() };
        let first = u.to_string();
        {
            let mut cache = self.cache.borrow_mut();
            if let Some(hit) = cache.get(&first).cloned() {
                cache.touch(&first); // most recently used
                return async move { Some(hit) }.boxed_local();
            }
        }
        if let Some(job) = self.pending.borrow().get(&first) {
            return job.clone().boxed_local();
        }
        let me = self.clone();
        let key = first.clone();
        let job: ImageJob = async move {
            let _permit = me.slots.acquire().await.ok();
            let mut u = u;
            let mut result = None;
            for _ in 0..4 {
                let headers = [("User-Agent", USER_AGENT.to_string()), ("Accept", "image/*".to_string())];
                let Ok(res) = me.http.get(u.as_str(), &headers, 15000, MAX_IMAGE_BYTES).await else { break };
                if (300..400).contains(&res.status) {
                    if let Some(loc) = res.header("location") {
                        match u.join(loc).ok().and_then(|n| allowed_image_url(n.as_str())) {
                            Some(next) => {
                                u = next;
                                continue;
                            }
                            None => break,
                        }
                    }
                }
                if res.status != 200 || res.body.is_empty() {
                    break;
                }
                let Some(mut mime) = sniff_mime(&res.body) else { break }; // not an image we can decode
                let mut data = res.body;
                if mime == "image/x-icon" {
                    // Web views often draw .ico files onto a canvas as nothing, so hand over a PNG instead.
                    let Some(png) = ico_to_png(&data) else { break };
                    data = png;
                    mime = "image/png";
                }
                let value = Rc::new(Art { data, mime: mime.to_string() });
                me.remember(&key, value.clone());
                result = Some(value);
                break;
            }
            me.pending.borrow_mut().remove(&key);
            result
        }
        .boxed_local()
        .shared();
        self.pending.borrow_mut().insert(first, job.clone());
        job.boxed_local()
    }

    pub async fn image_data_url(self: &Rc<Self>, raw_url: &str) -> Option<String> {
        self.fetch_image(raw_url).await.map(|a| a.data_url())
    }
}

pub fn sniff_mime(buf: &[u8]) -> Option<&'static str> {
    if buf.len() < 12 {
        return None;
    }
    if buf[..4] == [0x89, 0x50, 0x4e, 0x47] {
        return Some("image/png");
    }
    if buf[0] == 0xff && buf[1] == 0xd8 {
        return Some("image/jpeg");
    }
    if &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if &buf[0..3] == b"GIF" {
        return Some("image/gif");
    }
    if buf[..4] == [0, 0, 1, 0] {
        return Some("image/x-icon");
    }
    None
}

// ---------------------------------------------------------------- ICO -> PNG

/*
 * SteamGridDB's icons are often .ico files. Web views can show them in an <img>, but many
 * draw them onto a canvas as nothing at all (hence a black key), so icons are turned into
 * PNG here: the largest image in the file is used as-is if it is PNG, or decoded from BMP.
 */

fn u16le(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}
fn u32le(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}
fn i32le(d: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

/// RGBA pixels (top row first) -> PNG file.
fn encode_png(w: u32, h: u32, rgba: Vec<u8>) -> Option<Vec<u8>> {
    let img = image::RgbaImage::from_raw(w, h, rgba)?;
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(out)
}

/// One BMP-style (DIB) icon image -> RGBA, or None if it is a kind we don't read.
fn decode_dib(d: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if d.len() < 40 {
        return None;
    }
    let hdr = u32le(d, 0)? as usize;
    let w = i32le(d, 4)?;
    let h2 = i32le(d, 8)?.unsigned_abs();
    let bpp = u16le(d, 14)? as u32;
    let comp = u32le(d, 16)?;
    if hdr < 40 || hdr > d.len() || w <= 0 || h2 == 0 || h2 % 2 != 0 || w > 1024 || h2 / 2 > 1024 {
        return None;
    }
    let (w, h) = (w as usize, (h2 / 2) as usize); // height counts the colour image and the mask
    if ![1, 4, 8, 24, 32].contains(&bpp) || !(comp == 0 || (comp == 3 && bpp == 32)) {
        return None;
    }
    let colors = if bpp <= 8 {
        let c = u32le(d, 32)? as usize;
        if c != 0 { c } else { 1 << bpp }
    } else {
        0
    };
    let pal_at = hdr + if comp == 3 && hdr == 40 { 12 } else { 0 };
    let pix_at = pal_at + colors * 4;
    let stride = (w * bpp as usize).div_ceil(32) * 4;
    let mask_at = pix_at + stride * h;
    let mask_stride = w.div_ceil(32) * 4;
    if mask_at > d.len() {
        return None;
    }
    let has_mask = mask_at + mask_stride * h <= d.len();
    let byte = |at: usize| d.get(at).copied().unwrap_or(0);

    let mut out = vec![0u8; w * h * 4];
    let mut any_alpha = false;
    for y in 0..h {
        let row = pix_at + (h - 1 - y) * stride; // rows are stored bottom-up
        for x in 0..w {
            let o = (y * w + x) * 4;
            let (b, g, r, mut a) = (0u8, 0u8, 0u8, 255u8);
            let (b, g, r) = if bpp == 32 {
                let p = row + x * 4;
                a = byte(p + 3);
                if a != 0 {
                    any_alpha = true;
                }
                (byte(p), byte(p + 1), byte(p + 2))
            } else if bpp == 24 {
                let p = row + x * 3;
                (byte(p), byte(p + 1), byte(p + 2))
            } else {
                let _ = (b, g, r);
                let bit = x * bpp as usize;
                let idx = ((byte(row + (bit >> 3)) as usize) >> (8 - bpp as usize - (bit & 7))) & ((1 << bpp) - 1);
                let p = pal_at + idx.min(colors - 1) * 4;
                (byte(p), byte(p + 1), byte(p + 2))
            };
            out[o] = r;
            out[o + 1] = g;
            out[o + 2] = b;
            out[o + 3] = a;
        }
    }
    // Transparency comes from the 1-bit mask, unless the 32-bit image carries its own alpha.
    if has_mask && !(bpp == 32 && any_alpha) {
        for y in 0..h {
            let row = mask_at + (h - 1 - y) * mask_stride;
            for x in 0..w {
                let clear = (byte(row + (x >> 3)) >> (7 - (x & 7))) & 1;
                out[(y * w + x) * 4 + 3] = if clear != 0 { 0 } else { 255 };
            }
        }
    }
    Some((w as u32, h as u32, out))
}

/// .ico file -> PNG file of its largest image, or None if it can't be read.
pub fn ico_to_png(buf: &[u8]) -> Option<Vec<u8>> {
    if buf.len() < 22 || u16le(buf, 0)? != 0 || u16le(buf, 2)? != 1 {
        return None;
    }
    let count = u16le(buf, 4)? as usize;
    let mut entries = Vec::new();
    for i in 0..count {
        let e = 6 + i * 16;
        if e + 16 > buf.len() {
            break;
        }
        let size = u32le(buf, e + 8)? as usize;
        let at = u32le(buf, e + 12)? as usize;
        if size == 0 || at + size > buf.len() {
            continue;
        }
        let dim = |b: u8| if b == 0 { 256u32 } else { b as u32 };
        entries.push((dim(buf[e]) * dim(buf[e + 1]), u16le(buf, e + 6)?, &buf[at..at + size]));
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    for (_, _, data) in entries {
        if data.len() >= 4 && data[..4] == [0x89, 0x50, 0x4e, 0x47] {
            return Some(data.to_vec());
        }
        if let Some((w, h, rgba)) = decode_dib(data) {
            return encode_png(w, h, rgba);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::fake::{FakeHttp, ok};
    use crate::http::Resp;

    const KEY: &str = "abcdef0123456789";

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    fn png_bytes() -> Vec<u8> {
        crate::keyicon::tests::png(2, 2, |_, _| [1, 2, 3, 255])
    }

    #[test]
    fn valid_key_accepts_plain_alphanumeric_keys_only() {
        assert!(valid_key(KEY));
        assert!(valid_key("  abcdefgh  "));
        assert!(!valid_key("short"));
        assert!(!valid_key("has-dash-0123456"));
        assert!(!valid_key(""));
    }

    #[test]
    fn allowed_image_url_only_admits_steamgriddb_over_https() {
        assert!(allowed_image_url("https://cdn2.steamgriddb.com/grid/a.png").is_some());
        assert!(allowed_image_url("https://steamgriddb.com/x.png").is_some());
        assert!(allowed_image_url("https://s3.amazonaws.com/steamgriddb/x.png").is_some());
        assert!(allowed_image_url("https://s3.amazonaws.com/other/x.png").is_none());
        assert!(allowed_image_url("http://cdn2.steamgriddb.com/x.png").is_none());
        assert!(allowed_image_url("https://evil.com/steamgriddb.com.png").is_none());
        assert!(allowed_image_url("https://steamgriddb.com.evil.com/x.png").is_none());
        assert!(allowed_image_url("https://user:pw@cdn2.steamgriddb.com/x.png").is_none());
        assert!(allowed_image_url("not a url").is_none());
    }

    #[test]
    fn clean_item_drops_foreign_hosts_and_trims_fields() {
        let good = clean_item(&json!({ "id": 5, "url": "https://cdn2.steamgriddb.com/a.png", "thumb": "https://evil.com/t.png",
            "width": 600, "height": 900, "style": "alternate", "author": { "name": "x".repeat(100) }, "nsfw": 1 }))
        .unwrap();
        assert_eq!(good["thumb"], "https://cdn2.steamgriddb.com/a.png");
        assert_eq!(good["author"].as_str().unwrap().len(), 60);
        assert_eq!(good["nsfw"], true);
        assert!(clean_item(&json!({ "url": "https://evil.com/a.png" })).is_none());
        assert!(clean_item(&json!("nope")).is_none());
    }

    #[test]
    fn search_maps_results_and_sends_the_bearer_key() {
        let http = Rc::new(FakeHttp::default());
        http.on(|u, _| {
            u.contains("/search/autocomplete/half%20life")
                .then(|| ok(200, json!({ "success": true, "data": [{ "id": 1, "name": "Half-Life", "verified": true }, { "id": 0, "name": "bad" }] }).to_string()))
        });
        let sg = SteamGridDb::new(http.clone());
        let r = rt().block_on(sg.search(KEY, " half life ")).unwrap();
        assert_eq!(r, vec![json!({ "id": 1, "name": "Half-Life", "verified": true })]);
        let calls = http.calls.borrow();
        assert!(calls[0].1.iter().any(|(k, v)| k == "Authorization" && v == &format!("Bearer {KEY}")));
    }

    #[test]
    fn requests_without_a_usable_key_fail_before_the_network() {
        let http = Rc::new(FakeHttp::default());
        let sg = SteamGridDb::new(http.clone());
        let e = rt().block_on(sg.search("bad key!", "x")).unwrap_err();
        assert_eq!(e.code, "no_key");
        assert!(http.calls.borrow().is_empty());
    }

    #[test]
    fn http_errors_become_typed_errors() {
        for (status, code) in [(401, "bad_key"), (403, "bad_key"), (429, "rate_limited"), (500, "api")] {
            let http = Rc::new(FakeHttp::default());
            http.on(move |_, _| Some(ok(status, json!({ "success": false, "errors": ["boom"] }).to_string())));
            let sg = SteamGridDb::new(http);
            let e = rt().block_on(sg.search(KEY, "x")).unwrap_err();
            assert_eq!(e.code, code);
            if code == "api" {
                assert_eq!(e.message, "SteamGridDB error (HTTP 500): boom");
            }
        }
        let http = Rc::new(FakeHttp::default());
        http.on(|_, _| Some(Err(HttpErr::Network("down".into()))));
        assert_eq!(rt().block_on(SteamGridDb::new(http).search(KEY, "x")).unwrap_err().code, "network");
    }

    #[test]
    fn game_for_steam_app_returns_none_for_unknown_apps() {
        let http = Rc::new(FakeHttp::default());
        http.on(|u, _| u.ends_with("/games/steam/220").then(|| ok(200, json!({ "success": true, "data": { "id": 9, "name": "HL2" } }).to_string())));
        let sg = SteamGridDb::new(http);
        let r = rt();
        assert_eq!(r.block_on(sg.game_for_steam_app(KEY, "220")).unwrap(), Some(json!({ "id": 9, "name": "HL2" })));
        assert_eq!(r.block_on(sg.game_for_steam_app(KEY, "999")).unwrap(), None);
        assert_eq!(r.block_on(sg.game_for_steam_app(KEY, "abc")).unwrap(), None);
    }

    #[test]
    fn assets_builds_the_query_and_reports_paging() {
        let http = Rc::new(FakeHttp::default());
        http.on(|_, _| {
            Some(ok(200, json!({ "success": true, "page": 1, "total": 120, "limit": 50, "data": [
                { "id": 1, "url": "https://cdn2.steamgriddb.com/a.png" }, { "id": 2, "url": "https://evil.com/b.png" }] }).to_string()))
        });
        let sg = SteamGridDb::new(http.clone());
        let q = AssetQuery {
            game_id: json!(42),
            kind: "grids".into(),
            styles: json!(["alternate", "bad style!"]),
            dimensions: json!(["600x900"]),
            page: json!(1),
            nsfw: false,
            humor: true,
        };
        let r = rt().block_on(sg.assets(KEY, &q)).unwrap();
        assert_eq!(r["page"], 1);
        assert_eq!(r["hasMore"], true);
        assert_eq!(r["items"].as_array().unwrap().len(), 1);
        assert_eq!(
            http.urls()[0],
            "https://www.steamgriddb.com/api/v2/grids/game/42?styles=alternate&dimensions=600x900&types=static&nsfw=false&humor=any&epilepsy=false&page=1"
        );
        let bad = AssetQuery { kind: "videos".into(), ..q };
        assert_eq!(rt().block_on(sg.assets(KEY, &bad)).unwrap_err().code, "api");
    }

    #[test]
    fn fetch_image_fetches_validates_caches_and_refuses_foreign_hosts() {
        let http = Rc::new(FakeHttp::default());
        let png = png_bytes();
        let p2 = png.clone();
        http.on(move |u, _| u.ends_with("/a.png").then(|| ok(200, p2.clone())));
        http.on(|u, _| u.ends_with("/text").then(|| ok(200, "hello, this is not an image")));
        http.on(|u, _| {
            u.ends_with("/redirect").then(|| Ok(Resp { status: 302, headers: vec![("location".into(), "https://evil.com/x.png".into())], body: vec![] }))
        });
        let sg = SteamGridDb::new(http.clone());
        let r = rt();
        let a = r.block_on(sg.fetch_image("https://cdn2.steamgriddb.com/a.png")).unwrap();
        assert_eq!(a.mime, "image/png");
        assert_eq!(a.data, png);
        r.block_on(sg.fetch_image("https://cdn2.steamgriddb.com/a.png")).unwrap();
        assert_eq!(http.calls.borrow().len(), 1); // cached
        assert!(r.block_on(sg.fetch_image("https://evil.com/a.png")).is_none());
        assert!(r.block_on(sg.fetch_image("https://cdn2.steamgriddb.com/text")).is_none());
        assert!(r.block_on(sg.fetch_image("https://cdn2.steamgriddb.com/redirect")).is_none());
        assert_eq!(http.calls.borrow().len(), 3);
    }

    #[test]
    fn concurrent_fetches_of_one_image_share_a_single_request() {
        let http = Rc::new(FakeHttp { delay_ms: 20, ..Default::default() });
        let png = png_bytes();
        http.on(move |_, _| Some(ok(200, png.clone())));
        let sg = SteamGridDb::new(http.clone());
        let r = rt();
        let (a, b) = r.block_on(async { tokio::join!(sg.fetch_image("https://cdn2.steamgriddb.com/a.png"), sg.fetch_image("https://cdn2.steamgriddb.com/a.png")) });
        assert!(a.is_some() && b.is_some());
        assert_eq!(http.calls.borrow().len(), 1);
    }

    #[test]
    fn sniff_and_ico() {
        assert_eq!(sniff_mime(&png_bytes()), Some("image/png"));
        assert_eq!(sniff_mime(b"GIF89a......."), Some("image/gif"));
        assert_eq!(sniff_mime(b"RIFF....WEBPxx"), Some("image/webp"));
        assert_eq!(sniff_mime(b"short"), None);
        // A 2x2 32-bit icon
        let mut dib = Vec::new();
        dib.extend(40u32.to_le_bytes());
        dib.extend(2i32.to_le_bytes());
        dib.extend(4i32.to_le_bytes());
        dib.extend(1u16.to_le_bytes());
        dib.extend(32u16.to_le_bytes());
        dib.extend([0u8; 24]);
        for _ in 0..4 {
            dib.extend([0, 0, 255, 255]); // red, opaque
        }
        dib.extend([0u8; 8]); // mask
        let mut ico = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0];
        ico.extend((dib.len() as u32).to_le_bytes());
        ico.extend(22u32.to_le_bytes());
        ico.extend(&dib);
        let png = ico_to_png(&ico).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert!(ico_to_png(b"not an icon at all.....").is_none());
    }
}
