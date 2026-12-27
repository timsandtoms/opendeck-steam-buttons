//! Artwork for the property inspector.
//!
//! The inspector runs in a web view and cannot read Steam's files, so the plugin serves artwork
//! on 127.0.0.1 (random port + random path token). If the web view can't reach that server the
//! inspector asks for base64 over the plugin socket instead (see `resolve_data_url`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Semaphore;

use crate::http::Http;
use crate::steam::{Game, ScanCtx};
use crate::steamgriddb::SteamGridDb;

/// Picture bytes and their type.
#[derive(Debug, Clone, PartialEq)]
pub struct Art {
    pub data: Vec<u8>,
    pub mime: String,
}

impl Art {
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime, B64.encode(&self.data))
    }
}

/// Which artwork to try, in order, for each requested kind.
fn chain(kind: &str) -> Option<&'static [&'static str]> {
    match kind {
        "thumb" => Some(&["icon", "header", "portrait"]),
        "portrait" => Some(&["portrait", "header", "icon"]),
        "icon" => Some(&["icon", "portrait", "header"]),
        _ => None,
    }
}

fn cdn(kind: &str, id: u32) -> Vec<String> {
    let file = match kind {
        "portrait" => "library_600x900.jpg",
        "header" => "header.jpg",
        _ => return vec![],
    };
    vec![
        format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/{file}"),
        format!("https://steamcdn-a.akamaihd.net/steam/apps/{id}/{file}"),
    ]
}

fn mime_of_ext(path: &Path) -> &'static str {
    match crate::steam::ext_of(&path.to_string_lossy()).as_str() {
        "png" => "image/png",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        _ => "image/jpeg",
    }
}

/// How long to believe that there is no artwork. Steam may still be downloading it, or the
/// computer was offline.
const MISSING_FOR: Duration = Duration::from_secs(5 * 60);

/// Trust the bytes over the file name (Steam sometimes stores PNG data as .jpg).
pub fn sniff_mime(buf: &[u8], fallback: &str) -> String {
    if buf.len() > 4 {
        if buf[..4] == [0x89, 0x50, 0x4e, 0x47] {
            return "image/png".into();
        }
        if buf[0] == 0xff && buf[1] == 0xd8 {
            return "image/jpeg".into();
        }
        if buf.len() >= 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
            return "image/webp".into();
        }
        if buf[..4] == [0, 0, 1, 0] {
            return "image/x-icon".into();
        }
    }
    fallback.to_string()
}

async fn fetch_buffer(http: &dyn Http, url: &str) -> Option<Art> {
    let headers = [("User-Agent", concat!("SteamButtons/", env!("CARGO_PKG_VERSION")).to_string())];
    let res = http.get(url, &headers, 7000, 32 * 1024 * 1024).await.ok()?;
    if res.status != 200 {
        return None;
    }
    // Something else than a picture (a hotel's sign-in page, for example) is no artwork.
    let mime = sniff_mime(&res.body, "");
    (!mime.is_empty()).then_some(Art { data: res.body, mime })
}

/// The scanned library, for artwork lookups.
pub struct Library {
    pub by_key: HashMap<String, Game>,
    pub ctx: Rc<ScanCtx>,
}

/// A small map that forgets the oldest entries first.
pub struct Lru<V> {
    map: HashMap<String, V>,
    order: VecDeque<String>,
}

impl<V: Clone> Lru<V> {
    pub fn new() -> Self {
        Lru { map: HashMap::new(), order: VecDeque::new() }
    }
    pub fn get(&self, k: &str) -> Option<&V> {
        self.map.get(k)
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn insert(&mut self, k: String, v: V) {
        if self.map.insert(k.clone(), v).is_none() {
            self.order.push_back(k);
        }
    }
    /// Moves an entry to the newest end.
    pub fn touch(&mut self, k: &str) {
        if let Some(i) = self.order.iter().position(|x| x == k) {
            let key = self.order.remove(i).unwrap();
            self.order.push_back(key);
        }
    }
    pub fn remove(&mut self, k: &str) -> Option<V> {
        let v = self.map.remove(k)?;
        if let Some(i) = self.order.iter().position(|x| x == k) {
            self.order.remove(i);
        }
        Some(v)
    }
    pub fn pop_oldest(&mut self) -> Option<(String, V)> {
        let k = self.order.pop_front()?;
        let v = self.map.remove(&k)?;
        Some((k, v))
    }
    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
    pub fn retain(&mut self, f: impl Fn(&str, &V) -> bool) {
        let drop: Vec<String> = self.map.iter().filter(|(k, v)| !f(k, v)).map(|(k, _)| k.clone()).collect();
        for k in drop {
            self.remove(&k);
        }
    }
}

/// The result of an earlier lookup.
#[derive(Clone)]
enum Known {
    Art(Rc<Art>),
    MissingAt(Instant),
}

pub struct ArtService {
    pub library: RefCell<Option<Rc<Library>>>,
    /// Custom AppIDs typed in by the user: key -> game.
    pub extras: RefCell<HashMap<String, Game>>,
    pub allow_cdn: Cell<bool>,
    cache: RefCell<Lru<Known>>,
    slots: Semaphore,
    http: Rc<dyn Http>,
}

impl ArtService {
    pub fn new(http: Rc<dyn Http>) -> Self {
        ArtService {
            library: RefCell::new(None),
            extras: RefCell::new(HashMap::new()),
            allow_cdn: Cell::new(true),
            cache: RefCell::new(Lru::new()),
            slots: Semaphore::new(4),
            http,
        }
    }

    pub fn set_library(&self, by_key: HashMap<String, Game>, ctx: Rc<ScanCtx>) {
        *self.library.borrow_mut() = Some(Rc::new(Library { by_key, ctx }));
        // Artwork may have been added or changed in Steam since the last scan.
        self.cache.borrow_mut().clear();
    }

    /// Look for artwork again that wasn't found before: a game's, or with None every game's.
    pub fn forget_missing(&self, key: Option<&str>) {
        self.cache.borrow_mut().retain(|k, v| matches!(v, Known::Art(_)) || key.is_some_and(|key| k.split('|').next() != Some(key)));
        if let Some(lib) = self.library.borrow().as_ref() {
            lib.ctx.finder.forget();
        }
    }

    pub fn add_extra(&self, game: Game) {
        self.extras.borrow_mut().insert(game.key.clone(), game);
    }

    /// A game from the library, or one typed in by hand.
    pub fn game(&self, key: &str) -> Option<Game> {
        let lib = self.library.borrow().clone();
        lib.and_then(|l| l.by_key.get(key).cloned()).or_else(|| self.extras.borrow().get(key).cloned())
    }

    /// The library's record for a key (typed-in AppIDs not included).
    pub fn library_game(&self, key: &str) -> Option<Game> {
        self.library.borrow().as_ref().and_then(|l| l.by_key.get(key).cloned())
    }

    pub async fn resolve(&self, key: &str, kind: &str) -> Option<Rc<Art>> {
        let chain = chain(kind)?;
        let game = self.game(key)?;
        let ck = format!("{key}|{kind}");
        match self.cache.borrow().get(&ck) {
            Some(Known::Art(art)) => return Some(art.clone()),
            Some(Known::MissingAt(at)) if at.elapsed() < MISSING_FOR => return None,
            _ => {}
        }

        let mut out: Option<Art> = None;
        // Local files first, across the whole chain
        let ctx = self.library.borrow().as_ref().map(|l| l.ctx.clone());
        if let Some(ctx) = &ctx {
            for k in chain {
                if let Some(file) = ctx.finder.find_local(game.appid, k, &game.icon) {
                    if let Ok(data) = std::fs::read(&file) {
                        let mime = sniff_mime(&data, mime_of_ext(&file));
                        out = Some(Art { data, mime });
                        break;
                    }
                }
            }
        }
        // Then Steam's CDN (Steam apps only; the icon size has no stable URL)
        if out.is_none() && self.allow_cdn.get() && game.kind == "steam" {
            let _permit = self.slots.acquire().await.ok();
            'outer: for k in chain {
                for url in cdn(k, game.appid) {
                    out = fetch_buffer(self.http.as_ref(), &url).await;
                    if out.is_some() {
                        break 'outer;
                    }
                }
            }
        }

        let out = out.map(Rc::new);
        let mut cache = self.cache.borrow_mut();
        if cache.len() > 400 {
            cache.pop_oldest();
        }
        cache.insert(ck, out.clone().map_or(Known::MissingAt(Instant::now()), Known::Art));
        out
    }

    pub async fn resolve_data_url(&self, key: &str, kind: &str) -> Option<String> {
        self.resolve(key, kind).await.map(|a| a.data_url())
    }
}

/// Serves artwork to the inspector over plain HTTP on 127.0.0.1.
pub struct ImageServer {
    art: Rc<ArtService>,
    remote: Rc<SteamGridDb>,
    token: String,
    port: Cell<u16>,
}

impl ImageServer {
    pub fn new(art: Rc<ArtService>, remote: Rc<SteamGridDb>) -> Rc<Self> {
        Rc::new(ImageServer { art, remote, token: crate::js::random_hex(12), port: Cell::new(0) })
    }

    /// Starts the server on first use; gives back its base URL.
    pub fn start(self: &Rc<Self>) -> Result<String, String> {
        if self.port.get() == 0 {
            let std_listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
            std_listener.set_nonblocking(true).map_err(|e| e.to_string())?;
            let port = std_listener.local_addr().map_err(|e| e.to_string())?.port();
            let listener = tokio::net::TcpListener::from_std(std_listener).map_err(|e| e.to_string())?;
            self.port.set(port);
            let me = self.clone();
            tokio::task::spawn_local(async move {
                loop {
                    let Ok((sock, _)) = listener.accept().await else {
                        // Out of sockets, for example: wait instead of trying again in a tight loop.
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        continue;
                    };
                    let me = me.clone();
                    tokio::task::spawn_local(async move {
                        let _ = tokio::time::timeout(Duration::from_secs(60), me.handle(sock)).await;
                    });
                }
            });
        }
        Ok(self.base())
    }

    pub fn base(&self) -> String {
        format!("http://127.0.0.1:{}/{}", self.port.get(), self.token)
    }

    async fn handle(&self, mut sock: tokio::net::TcpStream) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
            match sock.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        let head = String::from_utf8_lossy(&buf);
        let target = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/").to_string();
        let (status, body) = self.route(&target).await;
        let mut resp = format!(
            "HTTP/1.1 {}\r\nAccess-Control-Allow-Origin: *\r\nCross-Origin-Resource-Policy: cross-origin\r\nCache-Control: private, max-age=120\r\nConnection: close\r\n",
            match status {
                200 => "200 OK",
                404 => "404 Not Found",
                _ => "500 Internal Server Error",
            }
        );
        let data = match body {
            Some(art) => {
                resp.push_str(&format!("Content-Type: {}\r\nContent-Length: {}\r\n\r\n", art.mime, art.data.len()));
                art.data.clone()
            }
            None => {
                let text: &[u8] = if status == 200 { b"ok" } else { b"" };
                resp.push_str(&format!("Content-Length: {}\r\n\r\n", text.len()));
                text.to_vec()
            }
        };
        let _ = sock.write_all(resp.as_bytes()).await;
        let _ = sock.write_all(&data).await;
        let _ = sock.shutdown().await;
    }

    async fn route(&self, target: &str) -> (u16, Option<Rc<Art>>) {
        let Ok(url) = url::Url::parse("http://127.0.0.1/").and_then(|b| b.join(target)) else { return (500, None) };
        let parts: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
        if parts.first() != Some(&self.token.as_str()) {
            return (404, None);
        }
        match parts.get(1).copied() {
            Some("ping") => (200, None),
            Some("img") if parts.len() == 4 => {
                let Some(key) = crate::js::decode_uri_component(parts[2]) else { return (500, None) };
                match self.art.resolve(&key, parts[3]).await {
                    Some(r) => (200, Some(r)),
                    None => (404, None),
                }
            }
            Some("sgdb") => {
                let u = url.query_pairs().find(|(k, _)| k == "u").map(|(_, v)| v.into_owned()).unwrap_or_default();
                match self.remote.fetch_image(&u).await {
                    Some(r) => (200, Some(r)),
                    None => (404, None),
                }
            }
            _ => (404, None),
        }
    }
}
