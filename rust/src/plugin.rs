//! Steam Buttons - the plugin itself.
//! Speaks the Stream Deck plugin protocol (as implemented by OpenDeck).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures_util::future::{LocalBoxFuture, Shared};
use indexmap::IndexMap;
use futures_util::{FutureExt, SinkExt, StreamExt};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use crate::friends::{FriendsTracker, status_rank};
use crate::http::{Http, NetHttp};
use crate::iconstore::{IconStore, default_data_dir, default_icon_dir, icon_id, resolve};
use crate::images::{ArtService, ImageServer, Lru};
use crate::js::{self, text, truthy};
use crate::keyicon::{BadgeLine, WHITE, add_badge, make_key_icon};
use crate::opener::open_steam_url;
use crate::pools::{Pool, PoolItem, PoolPicks, read_pools};
use crate::recent::{LibSnap, RecentTracker};
use crate::steam::{self, Game, STEAMID64_BASE, ScanCtx};
use crate::steamgriddb::{AssetQuery, SgdbError, SteamGridDb};
use crate::steamweb::{SteamWeb, WebError};
use crate::urltools::{GameRef, for_game, normalize_for_open};

const LAUNCH_ACTION: &str = "com.github.timsandtoms.steam-buttons.launch";
const RECENT_ACTION: &str = "com.github.timsandtoms.steam-buttons.recent";
const FRIENDS_ACTION: &str = "com.github.timsandtoms.steam-buttons.friends";
const POOL_KNOB: &str = "com.github.timsandtoms.steam-buttons.pool-knob";
const POOL_DISPLAY: &str = "com.github.timsandtoms.steam-buttons.pool-display";
const PROVIDERS: [&str; 4] = [RECENT_ACTION, FRIENDS_ACTION, POOL_KNOB, POOL_DISPLAY];
const RECENT_MAX: usize = 50;
const BUILT_IN_STYLES: [&str; 3] = ["cover", "fit", "icon"];
/// When a key has no artwork to show, how long to wait before each time it is looked for again.
const ARTWORK_RETRY_MS: [u64; 4] = if cfg!(test) { [100; 4] } else { [30_000, 2 * 60_000, 10 * 60_000, 30 * 60_000] };
/// After a device was plugged in or out, how long to wait before each time the pictures are sent again.
const DEVICE_REDRAW_MS: [u64; 3] = if cfg!(test) { [20; 3] } else { [1000, 3000, 6000] };

fn is_provider(action: &str) -> bool {
    PROVIDERS.contains(&action)
}

/// Settings as an object ({} for anything else).
fn as_obj(v: Option<&Value>) -> Value {
    match v {
        Some(Value::Object(m)) => Value::Object(m.clone()),
        _ => Value::Object(Map::new()),
    }
}

fn put(m: &mut Map<String, Value>, k: &str, v: Option<&Value>) {
    if let Some(v) = v {
        m.insert(k.to_string(), v.clone());
    }
}

/// The game a key shows or launches.
#[derive(Debug, Clone, PartialEq)]
pub struct DynGame {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub owned: Option<bool>,
}

impl DynGame {
    fn from_game(g: &Game) -> Self {
        DynGame { key: g.key.clone(), kind: g.kind.clone(), id: g.id.clone(), name: g.name.clone(), installed: g.installed, owned: None }
    }
    fn owned(mut self, owned: bool) -> Self {
        self.owned = Some(owned);
        self
    }
    fn json(&self) -> Value {
        let mut v = json!({ "key": self.key, "kind": self.kind, "id": self.id, "name": self.name, "installed": self.installed });
        if let Some(o) = self.owned {
            v["owned"] = json!(o);
        }
        v
    }
    fn url(&self, method: &str) -> Option<String> {
        normalize_for_open(&for_game(&GameRef { kind: &self.kind, id: &self.id }, method))
    }
}

/// One key (or knob) on a device.
struct KeyCtx {
    /// Changes each time the key appears, so late results for an older copy are dropped.
    serial: u64,
    action: String,
    settings: Value,
    applied_icon: Option<String>,
    visible: bool,
    /// Its inspector is showing: dynamic keys hold still while it is.
    panel_open: bool,
    /// The game held while the inspector is open (None: not holding; Some(None): there was none yet).
    held: Option<Option<DynGame>>,
    /// Dynamic keys: (game key, picture signature) on the key now.
    shown: Option<(String, String)>,
    /// Dynamic keys: counts the pictures made, so that a slow one can't replace a newer one.
    draws: u64,
    /// Dynamic keys: a game is shown, but no artwork was found for it.
    blank: bool,
    /// The title last set (None: never set).
    title: Option<Option<String>>,
    friend_who: Value,
    friend_idle: Value,
}

impl KeyCtx {
    fn new(serial: u64, action: String, settings: Value, visible: bool) -> Self {
        KeyCtx {
            serial,
            action,
            settings,
            applied_icon: None,
            visible,
            panel_open: false,
            held: None,
            shown: None,
            draws: 0,
            blank: false,
            title: None,
            friend_who: Value::Null,
            friend_idle: Value::Null,
        }
    }

    fn sel_key(&self) -> String {
        text(js::path(&self.settings, &["selected", "key"]))
    }
}

/// How a dynamic key's picture is made.
enum Load {
    Empty,
    Game { key: String, badge: Option<Vec<BadgeLine>> },
    Avatar(String),
}

struct Look {
    key: String,
    sig: String,
    load: Load,
}

struct LibState {
    key: String,
    data: Option<Value>,
    ctx: Option<Rc<ScanCtx>>,
    games: Rc<Vec<Game>>,
    at: f64,
}

#[derive(Clone, Default)]
struct PriceState {
    at: f64,
    text: String,
    normal: String,
    loading: bool,
}

type ScanJob = Shared<LocalBoxFuture<'static, Result<Value, String>>>;

/// A failed inspector command.
struct CmdError {
    code: Option<String>,
    message: String,
}

impl From<SgdbError> for CmdError {
    fn from(e: SgdbError) -> Self {
        CmdError { code: Some(e.code), message: e.message }
    }
}
impl From<WebError> for CmdError {
    fn from(e: WebError) -> Self {
        CmdError { code: Some(e.code), message: e.message }
    }
}
impl From<String> for CmdError {
    fn from(message: String) -> Self {
        CmdError { code: None, message }
    }
}

pub struct App {
    out: mpsc::UnboundedSender<String>,
    plugin_uuid: String,
    started: Instant,
    http: Rc<dyn Http>,
    art: Rc<ArtService>,
    sgdb: Rc<SteamGridDb>,
    image_server: Rc<ImageServer>,
    library: RefCell<LibState>,
    scanning: RefCell<Option<(String, ScanJob)>>,
    global: RefCell<Value>,
    global_arrived: Cell<bool>,
    global_notify: tokio::sync::Notify,
    global_seen: Cell<bool>,
    global_relayed: RefCell<String>,
    contexts: RefCell<IndexMap<String, KeyCtx>>,
    next_serial: Cell<u64>,
    custom_in_use: RefCell<HashMap<String, String>>,
    store: RefCell<IconStore>,
    store_moving: Cell<bool>,
    default_icons: RefCell<Lru<String>>,
    recent: Rc<RecentTracker>,
    picks: PoolPicks,
    played_cache: RefCell<(f64, Option<Rc<HashMap<String, f64>>>)>,
    web: Rc<SteamWeb>,
    owned_apps: RefCell<Rc<HashSet<String>>>,
    friends: Rc<FriendsTracker>,
    name_index: RefCell<Option<(Rc<Vec<Game>>, Rc<HashMap<String, Game>>)>>,
    avatar_icons: RefCell<Lru<String>>,
    prices: RefCell<HashMap<String, PriceState>>,
    panel_context: RefCell<Option<String>>,
    /// Counts devices coming and going.
    device_changes: Cell<u64>,
}

impl App {
    pub fn new(out: mpsc::UnboundedSender<String>, plugin_uuid: String) -> Rc<Self> {
        let http: Rc<dyn Http> = Rc::new(NetHttp::new());
        Self::with_http(out, plugin_uuid, http, default_data_dir())
    }

    pub fn with_http(out: mpsc::UnboundedSender<String>, plugin_uuid: String, http: Rc<dyn Http>, data_dir: PathBuf) -> Rc<Self> {
        Rc::new_cyclic(|weak: &std::rc::Weak<App>| {
            let art = Rc::new(ArtService::new(http.clone()));
            let sgdb = SteamGridDb::new(http.clone());
            let image_server = ImageServer::new(art.clone(), sgdb.clone());
            let web = Rc::new(SteamWeb::new(http.clone()));

            let w = weak.clone();
            let recent = RecentTracker::new(
                Box::new(move |force| {
                    let w = w.clone();
                    async move {
                        let app = w.upgrade()?;
                        app.global_ready().await;
                        if app.get_library(&app.steam_path(), force).await.is_err() {
                            return None;
                        }
                        let lib = app.library.borrow();
                        lib.ctx.as_ref().map(|ctx| LibSnap { games: lib.games.clone(), ctx: ctx.clone(), scanned_at: lib.at })
                    }
                    .boxed_local()
                }),
                RECENT_MAX,
                Box::new(js::now_ms),
            );
            let w = weak.clone();
            *recent.on_change.borrow_mut() = Some(Rc::new(move || {
                if let Some(app) = w.upgrade() {
                    for context in app.dynamic_contexts(RECENT_ACTION) {
                        app.render_dynamic(&context, false);
                        app.to_inspector_ctx(RECENT_ACTION, &context, json!({ "event": "slotChanged" }));
                    }
                }
            }));

            let (w1, w2) = (weak.clone(), weak.clone());
            let friends = FriendsTracker::new(
                web.clone(),
                Box::new(move || w1.upgrade().map(|a| text(a.global.borrow().get("steamApiKey")).trim().to_string()).unwrap_or_default()),
                Box::new(move || {
                    let w = w2.clone();
                    async move {
                        let app = w.upgrade()?;
                        app.my_steam_id().await
                    }
                    .boxed_local()
                }),
                Box::new(js::now_ms),
            );
            let w = weak.clone();
            *friends.on_change.borrow_mut() = Some(Rc::new(move || {
                if let Some(app) = w.upgrade() {
                    for context in app.dynamic_contexts(FRIENDS_ACTION) {
                        app.render_dynamic(&context, false);
                        app.to_inspector_ctx(FRIENDS_ACTION, &context, json!({ "event": "slotChanged" }));
                    }
                }
            }));

            App {
                out,
                plugin_uuid,
                started: Instant::now(),
                http,
                art,
                sgdb,
                image_server,
                library: RefCell::new(LibState { key: String::new(), data: None, ctx: None, games: Rc::new(vec![]), at: 0.0 }),
                scanning: RefCell::new(None),
                global: RefCell::new(json!({})),
                global_arrived: Cell::new(false),
                global_notify: tokio::sync::Notify::new(),
                global_seen: Cell::new(false),
                global_relayed: RefCell::new(String::new()),
                contexts: RefCell::new(IndexMap::new()),
                next_serial: Cell::new(1),
                custom_in_use: RefCell::new(HashMap::new()),
                store: RefCell::new(IconStore::new(default_icon_dir())),
                store_moving: Cell::new(false),
                default_icons: RefCell::new(Lru::new()),
                recent,
                picks: PoolPicks::new(Some(data_dir.join("pool-state.json")), Box::new(js::random), Box::new(js::now_ms)),
                played_cache: RefCell::new((0.0, None)),
                web,
                owned_apps: RefCell::new(Rc::new(HashSet::new())),
                friends,
                name_index: RefCell::new(None),
                avatar_icons: RefCell::new(Lru::new()),
                prices: RefCell::new(HashMap::new()),
                panel_context: RefCell::new(None),
                device_changes: Cell::new(0),
            }
        })
    }

    // ------------------------------------------------------------ plumbing

    fn send(&self, v: Value) {
        let _ = self.out.send(v.to_string());
    }

    pub fn log(&self, msg: &str) {
        eprintln!("[steam-buttons] {msg}");
        self.send(json!({ "event": "logMessage", "payload": { "message": msg } }));
    }

    fn to_inspector(&self, msg: &Value, payload: Value) {
        let mut m = Map::new();
        m.insert("event".into(), json!("sendToPropertyInspector"));
        put(&mut m, "action", msg.get("action"));
        put(&mut m, "context", msg.get("context"));
        m.insert("payload".into(), payload);
        self.send(Value::Object(m));
    }

    fn to_inspector_ctx(&self, action: &str, context: &str, payload: Value) {
        self.send(json!({ "event": "sendToPropertyInspector", "action": action, "context": context, "payload": payload }));
    }

    fn spawn(fut: impl std::future::Future<Output = ()> + 'static) {
        tokio::task::spawn_local(fut);
    }

    // ------------------------------------------------------ global settings

    fn steam_path(&self) -> String {
        text(self.global.borrow().get("steamPath"))
    }

    fn default_style(&self) -> String {
        let s = text(self.global.borrow().get("iconStyle"));
        if BUILT_IN_STYLES.contains(&s.as_str()) { s } else { "cover".into() }
    }

    fn default_method(&self) -> String {
        let m = text(self.global.borrow().get("defaultMethod"));
        if m.is_empty() { "run".into() } else { m }
    }

    fn icon_dir(&self) -> PathBuf {
        let v = text(self.global.borrow().get("iconFolder")).trim().to_string();
        if v.is_empty() { default_icon_dir() } else { PathBuf::from(v) }
    }

    /// The Steam folder is a global setting: wait (briefly) for it before the first scan.
    async fn global_ready(&self) {
        if self.global_arrived.get() {
            return;
        }
        let deadline = self.started + Duration::from_millis(1500);
        let _ = tokio::time::timeout_at(deadline.into(), self.global_notify.notified()).await;
    }

    // ------------------------------------------------------ library service

    /// The scan result is kept for the whole session (as long as this process runs). It is only
    /// redone when the inspector asks for a refresh or the Steam folder changes.
    async fn get_library(self: &Rc<Self>, steam_path: &str, force: bool) -> Result<Value, String> {
        let key = steam_path.to_string();
        {
            let lib = self.library.borrow();
            if let (false, Some(data), true) = (force, &lib.data, lib.key == key) {
                let mut d = data.clone();
                d["cached"] = json!(true);
                return Ok(d);
            }
        }
        let existing = self.scanning.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, j)| j.clone());
        if let Some(job) = existing {
            return job.await;
        }
        let me = self.clone();
        let path = key.clone();
        let job: ScanJob = async move {
            let t0 = js::now_ms();
            let p2 = path.clone();
            let result = tokio::task::spawn_blocking(move || steam::scan_library(&p2)).await.map_err(|e| e.to_string());
            let out = match result {
                Err(e) => Err(e),
                Ok(r) => {
                    let ctx = r.ctx.map(Rc::new);
                    let games = Rc::new(r.games);
                    if let Some(ctx) = &ctx {
                        me.art.set_library(games.iter().map(|g| (g.key.clone(), g.clone())).collect(), ctx.clone());
                    }
                    let mut meta = Map::new();
                    meta.insert("scanMs".into(), json!((js::now_ms() - t0).round() as i64));
                    meta.insert("scannedAt".into(), json!(js::iso_now()));
                    for (k, v) in r.meta {
                        meta.insert(k, v);
                    }
                    let n = games.len();
                    let ms = meta["scanMs"].clone();
                    let payload = json!({ "games": games.iter().map(|g| g.public()).collect::<Vec<_>>(), "meta": meta });
                    let old = me.library.replace(LibState { key: path.clone(), data: Some(payload.clone()), ctx, games, at: t0 });
                    me.default_icons.borrow_mut().clear();
                    me.log(&format!("Scanned Steam library: {n} entries in {ms} ms"));
                    if old.data.is_some() {
                        me.redraw_dynamic(); // names and artwork may have changed
                    }
                    let mut p = payload;
                    p["cached"] = json!(false);
                    Ok(p)
                }
            };
            let mut scanning = me.scanning.borrow_mut();
            if scanning.as_ref().is_some_and(|(k, _)| *k == path) {
                *scanning = None;
            }
            out
        }
        .boxed_local()
        .shared();
        *self.scanning.borrow_mut() = Some((key, job.clone()));
        job.await
    }

    /// Scans the library if that wasn't done yet.
    async fn ensure_library(self: &Rc<Self>) {
        self.global_ready().await;
        let _ = self.get_library(&self.steam_path(), false).await;
    }

    /// Custom AppIDs the user typed in (not part of the scan cache).
    fn register_custom(&self, id: &str, name: &str) -> Option<Game> {
        if !js::is_digits(id, 1, 10) {
            return None;
        }
        let appid: u64 = id.parse().ok()?;
        if appid == 0 || appid > u32::MAX as u64 {
            return None;
        }
        let game = Game {
            key: format!("c{appid}"),
            kind: "steam".into(),
            id: appid.to_string(),
            appid: appid as u32,
            name: name.to_string(),
            installed: false,
            icon: String::new(),
        };
        self.art.add_extra(game.clone());
        Some(game)
    }

    // --------------------------------------------------------- key contexts

    fn ctx_action(&self, context: &str) -> Option<String> {
        self.contexts.borrow().get(context).map(|c| c.action.clone())
    }

    fn ctx_settings(&self, context: &str) -> Value {
        self.contexts.borrow().get(context).map(|c| c.settings.clone()).unwrap_or_else(|| json!({}))
    }

    fn note_assignment(&self, context: &str, settings: &Value) {
        let k = text(js::path(settings, &["selected", "key"]));
        if let Some(rest) = k.strip_prefix('c') {
            self.custom_in_use.borrow_mut().insert(context.into(), rest.into());
        } else {
            self.custom_in_use.borrow_mut().remove(context);
        }
    }

    fn apply_icon(&self, context: &str, force: bool) {
        let (icon, had_icon) = {
            let mut contexts = self.contexts.borrow_mut();
            let Some(c) = contexts.get_mut(context) else { return };
            let icon = text(c.settings.get("icon"));
            if !force && c.applied_icon.as_deref() == Some(icon.as_str()) {
                return;
            }
            let had = c.applied_icon.as_ref().is_some_and(|s| !s.is_empty());
            c.applied_icon = Some(icon.clone());
            (icon, had)
        };
        if !icon.is_empty() {
            self.send(json!({ "event": "setImage", "context": context, "payload": { "image": icon, "target": 0 } }));
        } else if had_icon {
            // We set an icon earlier and it has been removed: hand the key back to its default image.
            // A key that never had a plugin icon is left alone so an icon chosen in OpenDeck survives.
            self.send(json!({ "event": "setImage", "context": context, "payload": { "target": 0 } }));
        }
    }

    async fn open_url_for_key(&self, context: &str, url: &str) {
        if !open_steam_url(url).await {
            // Last resort: let the host application open it.
            self.log(&format!("No OS launcher accepted {url}; asking the host to open it"));
            self.send(json!({ "event": "openUrl", "payload": { "url": url } }));
        }
        self.send(json!({ "event": "showOk", "context": context }));
    }

    async fn on_key_down(self: &Rc<Self>, msg: Value) {
        let context = text(msg.get("context"));
        let action = text(msg.get("action"));
        if is_provider(&action) {
            self.on_dynamic_key_down(&context, &action).await;
            return;
        }
        let from_event = js::path(&msg, &["payload", "settings"]).cloned();
        let cached = self.contexts.borrow().get(&context).map(|c| c.settings.clone());
        let settings = match (&from_event, &cached) {
            (Some(f), _) if truthy(f.get("url")) => f.clone(),
            (_, Some(c)) => c.clone(),
            (Some(f), None) if truthy(Some(f)) => f.clone(),
            _ => json!({}),
        };
        let raw = text(settings.get("url"));
        let Some(url) = normalize_for_open(&raw) else {
            self.log(&format!("Key pressed without a valid steam:// URL: {}", Value::String(raw)));
            self.send(json!({ "event": "showAlert", "context": context }));
            return;
        };
        self.open_url_for_key(&context, &url).await;
        self.note_launch(&text(js::path(&settings, &["selected", "key"])));
    }

    /// Launch Recent keys move a game launched from any of this plugin's keys to the top straight away.
    fn note_launch(&self, key: &str) {
        if key.is_empty() {
            return;
        }
        self.recent.note_launch(key);
        if self.recent.running_now() {
            let recent = self.recent.clone();
            Self::spawn(async move {
                recent.refresh(false).await;
            });
        }
    }

    // ------------------------------------------------------ saved game icons

    /*
     * Every icon that differs from the default is saved per game (iconstore.rs), and a game
     * assigned to a button later starts from it. When a saved icon changes - edited on another
     * button, or the file replaced by hand - every button showing that game follows.
     */

    /// True if these icon settings differ from the default.
    fn is_custom_icon(&self, s: &Value) -> bool {
        let style = text(s.get("iconStyle"));
        if style.is_empty() {
            return false;
        }
        if style == "custom" || style == "sgdb" || style == "saved" {
            return true;
        }
        style != self.default_style()
    }

    fn icon_sig(s: &Value) -> String {
        let or_null = |k: &str| s.get(k).filter(|v| truthy(Some(v))).cloned().unwrap_or(Value::Null);
        json!([text(s.get("icon")), text(s.get("iconStyle")), or_null("crop"), or_null("sgdb")]).to_string()
    }

    fn meta_of(s: &Value) -> Value {
        let mut m = Map::new();
        put(&mut m, "iconStyle", s.get("iconStyle"));
        for k in ["crop", "sgdb", "sgdbGame"] {
            if truthy(s.get(k)) {
                put(&mut m, k, s.get(k));
            }
        }
        Value::Object(m)
    }

    /// A game's default icon (the default style, made here), or "" when it has no artwork.
    async fn default_icon(self: &Rc<Self>, key: &str, style: &str) -> String {
        let style = if BUILT_IN_STYLES.contains(&style) { style.to_string() } else { self.default_style() };
        let ck = format!("{key}|{style}");
        if let Some(hit) = self.default_icons.borrow().get(&ck) {
            return hit.clone();
        }
        if self.art.game(key).is_none() {
            self.ensure_library().await; // a pool's key can be on screen before anything needed the library
        }
        let r = self.art.resolve(key, if style == "icon" { "icon" } else { "portrait" }).await;
        let icon = r.and_then(|r| make_key_icon(&r.data, &r.mime, &style)).unwrap_or_default();
        if icon.is_empty() {
            return icon; // not remembered: the artwork may turn up later
        }
        let mut cache = self.default_icons.borrow_mut();
        if cache.len() > 200 {
            cache.pop_oldest();
        }
        cache.insert(ck, icon.clone());
        icon
    }

    /// The saved icon as something setImage can show (files replaced by hand are scaled to fit).
    fn stored_icon(&self, id: &str) -> String {
        let mut store = self.store.borrow_mut();
        let Some(e) = store.get(id) else { return String::new() };
        if e.meta.get("iconStyle").and_then(Value::as_str) == Some("saved") {
            let Some(buf) = store.read_buffer(id) else { return String::new() };
            let mime = if buf.first() == Some(&0x89) { "image/png" } else { "image/jpeg" };
            return make_key_icon(&buf, mime, "cover").unwrap_or_default();
        }
        store.read_data_url(id).unwrap_or_default()
    }

    /// The icon settings a button gets for this game: the saved ones, or None when there are none.
    fn stored_icon_settings(&self, key: &str) -> Option<Value> {
        let id = icon_id(key)?;
        let e = self.store.borrow_mut().get(&id)?;
        let icon = self.stored_icon(&id);
        if icon.is_empty() {
            return None;
        }
        let mut m = Map::new();
        m.insert("icon".into(), json!(icon));
        for (k, v) in &e.meta {
            m.insert(k.clone(), v.clone());
        }
        let style = e.meta.get("iconStyle").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!("saved"));
        m.insert("iconStyle".into(), style);
        Some(Value::Object(m))
    }

    /// What any key shows for a game: its saved icon, else the default-style icon.
    async fn game_icon(self: &Rc<Self>, key: &str) -> String {
        if let Some(id) = icon_id(key) {
            if self.store.borrow_mut().has(&id) {
                let icon = self.stored_icon(&id);
                if !icon.is_empty() {
                    return icon;
                }
            }
        }
        self.default_icon(key, &self.default_style()).await
    }

    /// A Launch button's icon settings changed. Save non-default icons; forget the saved icon
    /// when the button was explicitly set back to the default. Then bring other buttons along.
    fn on_launch_icon_change(self: &Rc<Self>, context: &str, before: &Value, after: &Value) {
        let sel_key = text(js::path(after, &["selected", "key"]));
        let Some(id) = icon_id(&sel_key) else { return };
        if Self::icon_sig(before) == Self::icon_sig(after) {
            return;
        }
        let same_game = text(js::path(before, &["selected", "key"])) == sel_key && js::path(before, &["selected"]).is_some();
        let mut changed = false;
        if self.is_custom_icon(after) && truthy(after.get("icon")) {
            let name = text(js::path(after, &["selected", "name"]));
            changed = self.store.borrow_mut().save(&id, &name, &text(after.get("icon")), Some(&Self::meta_of(after)));
        } else if same_game && self.is_custom_icon(before) {
            changed = self.store.borrow_mut().remove(&id);
        }
        if changed {
            self.sync_game(id, Some(context.to_string()));
        }
    }

    /// A game's saved icon changed (or was deleted): update every button showing it, except
    /// `except` (the button the change came from).
    fn sync_game(self: &Rc<Self>, id: String, except: Option<String>) {
        let me = self.clone();
        Self::spawn(async move { me.sync_game_now(&id, except.as_deref()).await });
    }

    async fn sync_game_now(self: &Rc<Self>, id: &str, except: Option<&str>) {
        let entry = self.store.borrow_mut().get(id);
        let stored = if entry.is_some() { self.stored_icon(id) } else { String::new() };
        let keys: Vec<String> = self.contexts.borrow().keys().cloned().collect();
        for context in keys {
            if Some(context.as_str()) == except {
                continue;
            }
            let Some((serial, action, settings, shown_key)) =
                self.contexts.borrow().get(&context).map(|c| (c.serial, c.action.clone(), c.settings.clone(), c.shown.as_ref().map(|s| s.0.clone())))
            else {
                continue;
            };
            if action == LAUNCH_ACTION {
                let sel_key = text(js::path(&settings, &["selected", "key"]));
                if js::path(&settings, &["selected"]).filter(|v| truthy(Some(v))).is_none() || icon_id(&sel_key).as_deref() != Some(id) {
                    continue;
                }
                let mut s = settings.clone();
                if let Some(m) = s.as_object_mut() {
                    m.remove("crop");
                    m.remove("sgdb");
                    m.remove("sgdbGame");
                }
                if let (Some(e), false) = (&entry, stored.is_empty()) {
                    if let Some(m) = s.as_object_mut() {
                        for (k, v) in &e.meta {
                            m.insert(k.clone(), v.clone());
                        }
                        m.insert("icon".into(), json!(stored));
                        let at = if e.updated != 0.0 { e.updated } else { js::now_ms() };
                        m.insert("iconSyncedAt".into(), json!(at as i64));
                        if !truthy(m.get("iconStyle")) {
                            m.insert("iconStyle".into(), json!("saved"));
                        }
                    }
                } else if self.is_custom_icon(&settings) {
                    let style = self.default_style();
                    let icon = self.default_icon(&sel_key, &style).await;
                    if icon.is_empty() {
                        continue; // no artwork to be had right now: better the old icon than none
                    }
                    s["iconStyle"] = json!(style);
                    s["icon"] = json!(icon);
                } else {
                    continue;
                }
                if Self::icon_sig(&s) == Self::icon_sig(&settings) {
                    continue;
                }
                {
                    let mut contexts = self.contexts.borrow_mut();
                    let Some(c) = contexts.get_mut(&context).filter(|c| c.serial == serial) else { continue };
                    c.settings = s.clone();
                }
                self.send(json!({ "event": "setSettings", "context": context, "payload": s }));
                self.apply_icon(&context, false);
            } else if is_provider(&action) && shown_key.and_then(|k| icon_id(&k)).as_deref() == Some(id) {
                self.render_dynamic(&context, true);
            }
        }
    }

    fn store_ids_in_use(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for c in self.contexts.borrow().values() {
            let mut key = c.sel_key();
            if key.is_empty() {
                key = c.shown.as_ref().map(|s| s.0.clone()).unwrap_or_default();
            }
            if let Some(id) = icon_id(&key) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids
    }

    // --------------------------------------------------- dynamic-game keys

    /*
     * Some actions decide their game by themselves (Launch Recent: the Nth most recently
     * played). They share this machinery:
     *   entry(context) -> the game to show now, or None
     *   their key shows the game's saved icon, else its default-style icon;
     *   while the key's inspector is open, the key holds its game so the icon can be edited,
     *   and catches up when the inspector closes.
     */

    fn recent_rank(settings: &Value) -> usize {
        let n = js::number(settings.get("rank"));
        let n = if n.is_nan() || n == 0.0 { 1.0 } else { (n + 0.5).floor() };
        n.clamp(1.0, RECENT_MAX as f64) as usize
    }

    fn entry(&self, context: &str) -> Option<DynGame> {
        let action = self.ctx_action(context)?;
        match action.as_str() {
            RECENT_ACTION => {
                let rank = Self::recent_rank(&self.ctx_settings(context));
                self.recent.list.borrow().get(rank - 1).map(|e| DynGame::from_game(&e.game))
            }
            FRIENDS_ACTION => self.friends_entry(context),
            POOL_KNOB => {
                let pool = self.pool_of(&self.ctx_settings(context))?;
                let lp = self.last_played();
                self.pool_game(self.picks.current(&pool, lp.as_deref()))
            }
            POOL_DISPLAY => {
                let pool = self.display_pool(&self.ctx_settings(context))?;
                let lp = self.last_played();
                self.pool_game(self.picks.current(&pool, lp.as_deref()))
            }
            _ => None,
        }
    }

    fn dynamic_contexts(&self, action: &str) -> Vec<String> {
        self.contexts.borrow().iter().filter(|(_, c)| c.action == action && c.visible).map(|(k, _)| k.clone()).collect()
    }

    fn sync_provider_polling(self: &Rc<Self>, action: &str) {
        let active = !self.dynamic_contexts(action).is_empty();
        match action {
            RECENT_ACTION => {
                if active {
                    self.recent.start(5000);
                } else {
                    self.recent.stop();
                }
            }
            FRIENDS_ACTION => {
                if active {
                    self.update_friend_watch();
                    let ms = std::env::var("STEAMBUTTONS_FRIENDS_POLL_MS").ok().and_then(|v| v.parse().ok()).filter(|v| *v > 0).unwrap_or(30000);
                    self.friends.start(ms);
                    self.refresh_owned();
                } else if !self.friend_panel_open() {
                    self.friends.stop();
                }
            }
            _ => {}
        }
    }

    /// The game this dynamic key shows now (its held game while its inspector is open).
    fn dynamic_game(&self, context: &str) -> Option<DynGame> {
        let held = {
            let contexts = self.contexts.borrow();
            let c = contexts.get(context)?;
            if !is_provider(&c.action) {
                return None;
            }
            if c.panel_open { c.held.clone() } else { None }
        };
        match held {
            Some(Some(game)) => Some(game),
            Some(None) => {
                // The panel opened before there was a game to hold: hold the first one that turns up.
                let game = self.entry(context);
                if let (Some(c), Some(_)) = (self.contexts.borrow_mut().get_mut(context), &game) {
                    c.held = Some(game.clone());
                }
                game
            }
            None => self.entry(context),
        }
    }

    /// What the key should look like now.
    fn dynamic_look(&self, context: &str, action: &str, game: Option<&DynGame>) -> Look {
        if let Some(game) = game {
            let badge = if action == FRIENDS_ACTION { self.friends_price(context, game) } else { None };
            return Look {
                key: game.key.clone(),
                sig: format!("g:{}{}", game.key, badge.as_ref().map(|(sig, _)| format!("|{sig}")).unwrap_or_default()),
                load: Load::Game { key: game.key.clone(), badge: badge.map(|(_, lines)| lines) },
            };
        }
        if action == FRIENDS_ACTION {
            if let Some((sig, url)) = self.friends_idle(context) {
                return Look { key: String::new(), sig, load: Load::Avatar(url) };
            }
        }
        Look { key: String::new(), sig: String::new(), load: Load::Empty }
    }

    async fn load_look(self: &Rc<Self>, load: &Load) -> String {
        match load {
            Load::Empty => String::new(),
            Load::Avatar(url) => self.avatar_icon(url).await,
            Load::Game { key, badge } => {
                let icon = self.game_icon(key).await;
                match badge {
                    Some(lines) if !icon.is_empty() => add_badge(&icon, lines),
                    _ => icon,
                }
            }
        }
    }

    /// Puts the key's current game (icon and, if wanted, name) on it.
    fn render_dynamic(self: &Rc<Self>, context: &str, force: bool) {
        let Some(action) = self.ctx_action(context).filter(|a| is_provider(a)) else { return };
        let game = self.dynamic_game(context);
        let look = self.dynamic_look(context, &action, game.as_ref());
        let needs_image = {
            let mut contexts = self.contexts.borrow_mut();
            let Some(c) = contexts.get_mut(context) else { return };
            let needs = force || c.shown.as_ref().is_none_or(|s| s.1 != look.sig);
            if needs {
                c.shown = Some((look.key.clone(), look.sig.clone()));
                c.draws += 1;
            }
            needs.then_some((c.serial, c.draws))
        };
        match needs_image {
            Some(draw) => {
                let me = self.clone();
                let context = context.to_string();
                Self::spawn(async move {
                    let current = || me.contexts.borrow().get(&context).is_some_and(|c| (c.serial, c.draws) == draw);
                    let icon = me.load_look(&look.load).await;
                    if !current() {
                        return; // changed meanwhile
                    }
                    let blank = icon.is_empty() && game.is_some();
                    if let Some(c) = me.contexts.borrow_mut().get_mut(&context) {
                        c.blank = blank;
                    }
                    let payload = if icon.is_empty() { json!({ "target": 0 }) } else { json!({ "image": icon, "target": 0 }) };
                    me.send(json!({ "event": "setImage", "context": context, "payload": payload }));
                    me.render_title(&context, &action, game.as_ref(), force);
                    if !icon.is_empty() || matches!(look.load, Load::Empty) {
                        return;
                    }
                    // Steam may still be downloading the artwork, or the computer isn't online yet.
                    if let Some(g) = &game {
                        me.log(&format!("No artwork found for \"{}\" ({}) yet; the plugin will look again later", g.name, g.key));
                    }
                    for wait in ARTWORK_RETRY_MS {
                        tokio::time::sleep(Duration::from_millis(wait)).await;
                        if !current() {
                            return;
                        }
                        me.art.forget_missing(Some(&look.key));
                        let icon = me.load_look(&look.load).await;
                        if !icon.is_empty() {
                            if current() {
                                me.render_dynamic(&context, true);
                            }
                            return;
                        }
                    }
                });
            }
            None => self.render_title(context, &action, game.as_ref(), force),
        }
    }

    /// Draws every key that chooses its own game again.
    fn redraw_dynamic(self: &Rc<Self>) {
        for action in PROVIDERS {
            for k in self.dynamic_contexts(action) {
                self.render_dynamic(&k, true);
            }
        }
    }

    /*
     * When a device is plugged in or out, OpenDeck draws the keys of every device again, but from
     * the copy of the profile it loaded earlier, without the pictures that were set since. Those
     * keys would show the action's own picture until something changes them. The plugin only hears
     * about the new device's keys (willAppear), so it sends the pictures of all keys again. A few
     * times, because OpenDeck misses a picture that arrives before it has drawn the key.
     */
    fn on_devices_changed(self: &Rc<Self>) {
        let change = self.device_changes.get() + 1;
        self.device_changes.set(change);
        let me = self.clone();
        Self::spawn(async move {
            for wait in DEVICE_REDRAW_MS {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                if me.device_changes.get() != change {
                    return; // another device came or went: its own round follows
                }
                let launch: Vec<String> = me.contexts.borrow().iter().filter(|(_, c)| c.action == LAUNCH_ACTION).map(|(k, _)| k.clone()).collect();
                for context in launch {
                    me.apply_icon(&context, true);
                }
                me.redraw_dynamic();
            }
        });
    }

    /// The title is only touched when "Show the game's name" is on (or was just turned off), so a
    /// title typed into OpenDeck is left alone otherwise. Knobs' screen strips always get it.
    fn render_title(&self, context: &str, action: &str, game: Option<&DynGame>, force: bool) {
        let mut contexts = self.contexts.borrow_mut();
        let Some(c) = contexts.get_mut(context) else { return };
        let show_name = truthy(c.settings.get("showName"));
        let title: Option<String> = if action == POOL_KNOB || action == POOL_DISPLAY {
            None
        } else if show_name {
            Some(game.map(|g| g.name.clone()).unwrap_or_default())
        } else {
            None
        };
        let mut out = None;
        if let Some(t) = &title {
            if force || c.title.as_ref() != Some(&Some(t.clone())) {
                out = Some(t.clone());
            }
        } else if c.title.as_ref().is_some_and(|t| t.as_ref().is_some_and(|s| !s.is_empty())) {
            out = Some(String::new());
        }
        c.title = Some(title);
        drop(contexts);
        if let Some(t) = out {
            self.send(json!({ "event": "setTitle", "context": context, "payload": { "title": t, "target": 0 } }));
        }
    }

    async fn on_dynamic_key_down(self: &Rc<Self>, context: &str, action: &str) {
        // What the key shows is what it launches, even if the list has changed this very moment.
        let mut game = self.dynamic_game(context);
        if game.is_none() && action == RECENT_ACTION {
            self.recent.refresh(false).await;
            game = self.dynamic_game(context);
        }
        if action == FRIENDS_ACTION {
            if let Some(g) = &game {
                self.friends_open(context, g).await;
                return;
            }
        }
        self.launch_game(context, game).await;
    }

    /// The inspector of a dynamic key opened: hold the key on its current game.
    fn hold_dynamic(&self, context: &str) {
        let Some(action) = self.ctx_action(context) else { return };
        if !is_provider(&action) || action == POOL_KNOB || action == POOL_DISPLAY {
            return;
        }
        let was_open = {
            let mut contexts = self.contexts.borrow_mut();
            let Some(c) = contexts.get_mut(context) else { return };
            let was = c.panel_open;
            c.panel_open = true;
            was
        };
        if !was_open {
            let held = self.entry(context);
            if let Some(c) = self.contexts.borrow_mut().get_mut(context) {
                c.held = Some(held);
            }
        }
    }

    /// It closed (or another key's inspector took over): catch up.
    fn release_dynamic(self: &Rc<Self>, context: &str) {
        {
            let mut contexts = self.contexts.borrow_mut();
            let Some(c) = contexts.get_mut(context) else { return };
            if !c.panel_open {
                return;
            }
            c.panel_open = false;
            c.held = None;
        }
        self.render_dynamic(context, false);
    }

    /// What the dynamic key's inspector needs: the game it shows and that game's icon settings.
    async fn slot_state(self: &Rc<Self>, context: &str) -> Value {
        let game = self.dynamic_game(context);
        let blank = self.contexts.borrow().get(context).is_some_and(|c| c.blank);
        let mut icon = Value::Null;
        if let Some(g) = &game {
            if blank {
                self.art.forget_missing(Some(&g.key)); // someone is looking at it: try again now
            }
            icon = match self.stored_icon_settings(&g.key) {
                Some(v) => v,
                None => {
                    let style = self.default_style();
                    json!({ "iconStyle": style, "icon": self.default_icon(&g.key, &style).await })
                }
            };
            if blank && truthy(icon.get("icon")) {
                self.render_dynamic(context, true); // found this time, so the key gets it too
            }
        }
        let (action, held) = self.contexts.borrow().get(context).map(|c| (c.action.clone(), c.panel_open)).unwrap_or_default();
        let mut out = json!({ "event": "slotState", "game": game.as_ref().map(|g| g.json()), "iconSettings": icon, "held": held });
        if action == RECENT_ACTION {
            out["items"] = json!(self.recent.list.borrow().iter().map(|e| json!({ "key": e.key, "name": e.name, "t": e.t })).collect::<Vec<_>>());
            out["steamFound"] = json!(self.library.borrow().ctx.is_some());
        }
        if action == FRIENDS_ACTION {
            out["who"] = self.contexts.borrow().get(context).map(|c| c.friend_who.clone()).unwrap_or(Value::Null);
            if game.is_none() {
                self.friends_idle(context);
                out["idle"] = self.contexts.borrow().get(context).map(|c| c.friend_idle.clone()).unwrap_or(Value::Null);
            }
            out["owned"] = game.as_ref().map(|g| json!(g.owned.unwrap_or(false))).unwrap_or(Value::Null);
            let ids = self.friend_ids_of(context);
            let people = self.friends.people.borrow();
            out["friends"] = json!(ids
                .iter()
                .filter_map(|id| people.get(id))
                .map(|t| json!({ "id": t.p.id, "name": t.p.name, "state": t.p.state, "gameName": t.p.game_name, "visible": t.p.visible }))
                .collect::<Vec<_>>());
            out["error"] = self.friends.error.borrow().as_ref().map(|e| json!({ "code": e.code, "message": e.message })).unwrap_or(Value::Null);
            out["hasKey"] = json!(!text(self.global.borrow().get("steamApiKey")).trim().is_empty());
        }
        out
    }

    /// A dynamic key's inspector edited its game's icon.
    fn save_game_icon(self: &Rc<Self>, p: &Value) {
        let game = as_obj(p.get("game"));
        let Some(id) = icon_id(&text(game.get("key"))) else { return };
        let s = as_obj(p.get("settings"));
        let changed = if self.is_custom_icon(&s) && truthy(s.get("icon")) {
            self.store.borrow_mut().save(&id, &text(game.get("name")), &text(s.get("icon")), Some(&Self::meta_of(&s)))
        } else {
            self.store.borrow_mut().remove(&id)
        };
        if changed {
            self.sync_game(id, None);
        }
    }

    // --------------------------------------------------------- game pools

    /*
     * Pool Knob: turning it moves through a pool's games (in order or at random), pressing it
     * launches (or picks at random), and on a device with a screen strip it shows the pick.
     * Pool Display: a key (or strip) that shows the latest pick from one or more pools, and
     * launches it when pressed. Pools are kept in the global settings (pools.rs).
     */

    fn last_played(&self) -> Option<Rc<HashMap<String, f64>>> {
        let ctx = self.library.borrow().ctx.clone()?;
        let mut cache = self.played_cache.borrow_mut();
        if cache.1.is_none() || js::now_ms() - cache.0 > 30000.0 {
            *cache = (js::now_ms(), Some(Rc::new(steam::read_last_played(&ctx))));
        }
        cache.1.clone()
    }

    fn all_pools(&self) -> Vec<Pool> {
        read_pools(&self.global.borrow())
    }

    fn pool_of(&self, settings: &Value) -> Option<Pool> {
        let id = settings.get("pool")?.as_str()?.to_string();
        self.all_pools().into_iter().find(|p| p.id == id)
    }

    fn display_pools(&self, settings: &Value) -> Vec<Pool> {
        let ids: Vec<Value> = settings.get("pools").and_then(Value::as_array).cloned().unwrap_or_default();
        let pools = self.all_pools();
        if ids.is_empty() {
            return pools;
        }
        pools.into_iter().filter(|p| ids.iter().any(|i| i.as_str() == Some(p.id.as_str()))).collect()
    }

    /// The display's pool whose pick changed most recently.
    fn display_pool(&self, settings: &Value) -> Option<Pool> {
        let mut best: Option<Pool> = None;
        for p in self.display_pools(settings) {
            if !p.items.is_empty() && best.as_ref().is_none_or(|b| self.picks.changed_at(&p.id) > self.picks.changed_at(&b.id)) {
                best = Some(p);
            }
        }
        best
    }

    fn pool_game(&self, item: Option<PoolItem>) -> Option<DynGame> {
        let item = item?;
        if let Some(lib) = self.art.library_game(&item.key) {
            return Some(DynGame::from_game(&lib));
        }
        if let Some(rest) = item.key.strip_prefix('c') {
            self.register_custom(rest, &item.name);
        }
        Some(DynGame { key: item.key, kind: item.kind, id: item.id, name: item.name, installed: false, owned: None })
    }

    /// A pool's pick changed: update every knob and display that shows it.
    fn pool_changed(self: &Rc<Self>, pool_id: &str) {
        let list: Vec<(String, String, Value)> = self.contexts.borrow().iter().map(|(k, c)| (k.clone(), c.action.clone(), c.settings.clone())).collect();
        for (context, action, settings) in list {
            let shows = (action == POOL_KNOB && settings.get("pool").and_then(Value::as_str) == Some(pool_id))
                || (action == POOL_DISPLAY && self.display_pools(&settings).iter().any(|p| p.id == pool_id));
            if !shows {
                continue;
            }
            self.render_dynamic(&context, false);
            self.to_inspector_ctx(&action, &context, json!({ "event": "slotChanged" }));
        }
    }

    async fn launch_game(&self, context: &str, game: Option<DynGame>) {
        let url = game.as_ref().and_then(|g| g.url(&self.default_method()));
        let (Some(game), Some(url)) = (game, url) else {
            self.send(json!({ "event": "showAlert", "context": context }));
            return;
        };
        self.open_url_for_key(context, &url).await;
        self.note_launch(&game.key);
    }

    /// What turning one way does: settings.cw (clockwise, positive ticks) and settings.ccw
    /// (counterclockwise, negative ticks). Knobs set up before these existed had one "turn" mode.
    fn turn_action(settings: &Value, clockwise: bool) -> &'static str {
        let own = text(settings.get(if clockwise { "cw" } else { "ccw" }));
        for a in ["next", "previous", "random", "back"] {
            if own == a {
                return a;
            }
        }
        match text(settings.get("turn")).as_str() {
            "random" => {
                if clockwise {
                    "random"
                } else {
                    "back"
                }
            }
            "shuffle" => "random",
            _ => {
                if clockwise {
                    "next"
                } else {
                    "previous"
                }
            }
        }
    }

    fn on_dial_rotate(self: &Rc<Self>, msg: &Value) {
        let context = text(msg.get("context"));
        if self.ctx_action(&context).as_deref() != Some(POOL_KNOB) {
            return;
        }
        let settings = self.ctx_settings(&context);
        let Some(pool) = self.pool_of(&settings).filter(|p| !p.items.is_empty()) else {
            self.send(json!({ "event": "showAlert", "context": context }));
            return;
        };
        let t = js::num_or0(js::path(msg, &["payload", "ticks"]));
        let ticks = ((t + 0.5).floor() as i64).clamp(-20, 20);
        if ticks == 0 {
            return;
        }
        let action = Self::turn_action(&settings, ticks > 0);
        let n = ticks.abs();
        let lp = self.last_played();
        let lp = lp.as_deref();
        match action {
            "next" => self.picks.turn(&pool, n, "scroll", lp),
            "previous" => self.picks.turn(&pool, -n, "scroll", lp),
            "random" => self.picks.turn(&pool, n, "random", lp),
            _ => self.picks.turn(&pool, -n, "random", lp), // back through earlier picks
        };
        self.pool_changed(&pool.id);
    }

    /// Knob press or screen tap: launch the pick, pick at random, or nothing (per the knob's settings).
    async fn on_dial_press(self: &Rc<Self>, msg: Value, which: &str) {
        let context = text(msg.get("context"));
        let Some(action) = self.ctx_action(&context) else { return };
        let settings = self.ctx_settings(&context);
        let what = {
            let w = text(settings.get(which));
            if w.is_empty() { "launch".to_string() } else { w }
        };
        if action == POOL_DISPLAY || what == "launch" {
            let game = self.dynamic_game(&context);
            self.launch_game(&context, game).await;
            return;
        }
        if action == POOL_KNOB && what == "random" {
            let Some(pool) = self.pool_of(&settings).filter(|p| !p.items.is_empty()) else {
                self.send(json!({ "event": "showAlert", "context": context }));
                return;
            };
            let lp = self.last_played();
            self.picks.shuffle(&pool, lp.as_deref());
            self.pool_changed(&pool.id);
        }
    }

    // ------------------------------------------------------- Launch Friends

    /*
     * Launch Friends keys show and launch the game that one of the chosen friends most recently
     * started. Friends' status comes from Steam's servers with the person's own Web API key
     * (steamweb.rs), checked every 30 seconds while such a key is on screen.
     */

    async fn my_steam_id(self: &Rc<Self>) -> Option<String> {
        self.global_ready().await;
        self.get_library(&self.steam_path(), false).await.ok()?;
        let lib = self.library.borrow();
        let account = text(lib.data.as_ref().and_then(|d| js::path(d, &["meta", "user", "accountId"])));
        if !js::is_digits(&account, 1, 20) {
            return None;
        }
        let n: u64 = account.parse().ok()?;
        Some((STEAMID64_BASE + n).to_string())
    }

    fn friend_panel_open(&self) -> bool {
        self.contexts.borrow().values().any(|c| c.action == FRIENDS_ACTION && c.panel_open)
    }

    fn friend_ids_of(&self, context: &str) -> Vec<String> {
        let settings = self.ctx_settings(context);
        settings
            .get("friends")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|v| text(Some(v))).filter(|id| js::is_digits(id, 17, 17)).take(100).collect())
            .unwrap_or_default()
    }

    /// Tells the tracker which friends any Launch Friends key follows.
    fn update_friend_watch(&self) {
        let keys: Vec<String> = self.contexts.borrow().iter().filter(|(_, c)| c.action == FRIENDS_ACTION).map(|(k, _)| k.clone()).collect();
        let mut ids = HashSet::new();
        for k in keys {
            ids.extend(self.friend_ids_of(&k));
        }
        self.friends.watch(ids);
    }

    fn refresh_owned(self: &Rc<Self>) {
        let me = self.clone();
        Self::spawn(async move {
            let owned = me.friends.owned().await;
            let before = me.owned_apps.replace(owned.clone());
            if owned != before {
                me.friends.changed();
            }
        });
    }

    fn library_by_name(&self) -> Rc<HashMap<String, Game>> {
        let games = self.library.borrow().games.clone();
        if let Some((g, map)) = self.name_index.borrow().as_ref() {
            if Rc::ptr_eq(g, &games) {
                return map.clone();
            }
        }
        let mut map = HashMap::new();
        for g in games.iter() {
            let n = norm_name(&g.name);
            if !n.is_empty() && !map.contains_key(&n) {
                map.insert(n, g.clone());
            }
        }
        let map = Rc::new(map);
        *self.name_index.borrow_mut() = Some((games, map.clone()));
        map
    }

    /// Turns what a friend is playing into (game, owned, the library's record).
    fn friend_game(&self, game_id: &str, game_name: &str) -> Option<(DynGame, bool, Option<Game>)> {
        let appid = js::str_number(game_id);
        if !game_id.is_empty() && appid > 0.0 && appid <= 4294967295.0 {
            let appid = appid as u64;
            if let Some(lib) = self.art.library_game(&format!("s{appid}")) {
                return Some((DynGame::from_game(&lib).owned(true), true, Some(lib)));
            }
            let name = if game_name.is_empty() { format!("AppID {appid}") } else { game_name.to_string() };
            let g = self.register_custom(&appid.to_string(), &name)?;
            let owned = self.owned_apps.borrow().contains(&appid.to_string());
            return Some((DynGame::from_game(&g).owned(owned), owned, None));
        }
        // A non-Steam game: only if this computer has something with the same name.
        if game_name.is_empty() {
            return None;
        }
        let lib = self.library_by_name().get(&norm_name(game_name)).cloned()?;
        Some((DynGame::from_game(&lib).owned(true), true, Some(lib)))
    }

    /// The game the chosen friends most recently started (that fits the key's "which games" choice).
    fn friends_entry(&self, context: &str) -> Option<DynGame> {
        let settings = self.ctx_settings(context);
        let scope = match text(settings.get("scope")).as_str() {
            "owned" => "owned",
            "any" => "any",
            _ => "installed",
        };
        let mut best: Option<(DynGame, f64, String)> = None;
        for id in self.friend_ids_of(context) {
            let Some(t) = self.friends.people.borrow().get(&id).cloned() else { continue };
            if t.p.game_id.is_empty() && t.p.game_name.is_empty() {
                continue;
            }
            let Some((game, owned, lib)) = self.friend_game(&t.p.game_id, &t.p.game_name) else { continue };
            if scope == "installed" && !lib.as_ref().is_some_and(|l| l.installed) {
                continue;
            }
            if scope == "owned" && !owned {
                continue;
            }
            if best.as_ref().is_none_or(|b| t.game_since > b.1) {
                best = Some((game, t.game_since, t.p.name.clone()));
            }
        }
        let who = best.as_ref().map(|(_, since, name)| json!({ "name": name, "since": since })).unwrap_or(Value::Null);
        if let Some(c) = self.contexts.borrow_mut().get_mut(context) {
            c.friend_who = who;
        }
        if let Some((game, _, _)) = best {
            let last = json!({ "key": game.key, "kind": game.kind, "id": game.id, "name": game.name, "owned": game.owned.unwrap_or(false) });
            let s_last = settings.get("last");
            let differs = !truthy(s_last)
                || s_last.and_then(|l| l.get("key")) != Some(&last["key"])
                || s_last.and_then(|l| l.get("owned")) != Some(&last["owned"]);
            if differs {
                let mut s = settings.clone();
                s["last"] = last;
                if let Some(c) = self.contexts.borrow_mut().get_mut(context) {
                    c.settings = s.clone();
                }
                self.send(json!({ "event": "setSettings", "context": context, "payload": s }));
            }
            return Some(game);
        }
        let last = settings.get("last").filter(|l| truthy(Some(l)));
        if let (true, Some(last)) = (truthy(settings.get("keepLast")), last) {
            let k = text(last.get("key"));
            let ok = k.len() > 1 && matches!(k.as_bytes()[0], b's' | b'c' | b'n') && k[1..].bytes().all(|b| b.is_ascii_digit());
            if ok {
                if let Some(rest) = k.strip_prefix('c') {
                    self.register_custom(rest, &text(last.get("name")));
                }
                if let Some(lib) = self.art.library_game(&k) {
                    return Some(DynGame::from_game(&lib).owned(true));
                }
                let kind = text(last.get("kind"));
                return Some(DynGame {
                    key: k,
                    kind: if kind.is_empty() { "steam".into() } else { kind },
                    id: match last.get("id") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Number(n)) => js::num_text(n.as_f64().unwrap_or(0.0)),
                        _ => "undefined".into(),
                    },
                    name: text(last.get("name")),
                    installed: false,
                    owned: Some(truthy(last.get("owned"))),
                });
            }
        }
        None
    }

    /// Nobody is playing: show the chosen friend who is online (then away, then busy), most
    /// recent first. Gives back (picture signature, avatar URL).
    fn friends_idle(&self, context: &str) -> Option<(String, String)> {
        let mut best: Option<(crate::friends::Tracked, i64)> = None;
        for id in self.friend_ids_of(context) {
            let Some(t) = self.friends.people.borrow().get(&id).cloned() else { continue };
            if t.p.state == 0 {
                continue;
            }
            let r = status_rank(t.p.state);
            if best.as_ref().is_none_or(|b| r < b.1 || (r == b.1 && t.online_since > b.0.online_since)) {
                best = Some((t, r));
            }
        }
        let idle = best.as_ref().map(|(t, _)| json!({ "name": t.p.name, "state": t.p.state })).unwrap_or(Value::Null);
        if let Some(c) = self.contexts.borrow_mut().get_mut(context) {
            c.friend_idle = idle;
        }
        let (t, _) = best?;
        if t.p.avatar.is_empty() {
            return None;
        }
        Some((format!("friend:{}:{}", t.p.id, t.p.avatar), t.p.avatar))
    }

    async fn avatar_icon(&self, url: &str) -> String {
        if let Some(hit) = self.avatar_icons.borrow().get(url) {
            return hit.clone();
        }
        let r = self.web.avatar(url).await;
        let icon = r.and_then(|r| make_key_icon(&r.data, &r.mime, "cover")).unwrap_or_default();
        let mut cache = self.avatar_icons.borrow_mut();
        if cache.len() > 100 {
            cache.pop_oldest();
        }
        if !icon.is_empty() {
            cache.insert(url.to_string(), icon.clone());
        }
        icon
    }

    /// The store price on not-owned games, if the key asks for it: (signature, badge lines).
    fn friends_price(&self, context: &str, game: &DynGame) -> Option<(String, Vec<BadgeLine>)> {
        let settings = self.ctx_settings(context);
        if !truthy(settings.get("showPrice")) || game.owned.unwrap_or(false) || game.kind != "steam" {
            return None;
        }
        let cc = text(self.global.borrow().get("priceCountry")).to_uppercase();
        let pk = format!("{}|{cc}", game.id);
        let known = self.prices.borrow().get(&pk).cloned();
        if known.as_ref().is_none_or(|k| js::now_ms() - k.at > 60.0 * 60.0 * 1000.0) && !known.as_ref().is_some_and(|k| k.loading) {
            let mut st = known.clone().unwrap_or_default();
            st.loading = true;
            self.prices.borrow_mut().insert(pk.clone(), st);
            if let Some(me) = self.self_rc() {
                let id = game.id.clone();
                Self::spawn(async move {
                    let r = me.web.price(&id, &cc).await;
                    let st = match r {
                        Ok(p) => PriceState {
                            at: js::now_ms(),
                            text: p.as_ref().map(|p| p.text.clone()).unwrap_or_default(),
                            normal: p.map(|p| p.normal).unwrap_or_default(),
                            loading: false,
                        },
                        // retry in ~10 minutes
                        Err(_) => PriceState {
                            at: js::now_ms() - 50.0 * 60.0 * 1000.0,
                            text: known.as_ref().map(|k| k.text.clone()).unwrap_or_default(),
                            normal: known.as_ref().map(|k| k.normal.clone()).unwrap_or_default(),
                            loading: false,
                        },
                    };
                    me.prices.borrow_mut().insert(pk, st);
                    for k in me.dynamic_contexts(FRIENDS_ACTION) {
                        me.render_dynamic(&k, false);
                    }
                });
            }
        }
        let pr = self.prices.borrow().get(&format!("{}|{}", game.id, text(self.global.borrow().get("priceCountry")).to_uppercase())).cloned()?;
        if pr.text.is_empty() {
            return None;
        }
        // On sale: the sale price in green above the normal price. Otherwise just the price.
        let lines = if !pr.normal.is_empty() {
            vec![BadgeLine { text: pr.text.clone(), color: [164, 208, 7] }, BadgeLine { text: pr.normal.clone(), color: WHITE }]
        } else {
            vec![BadgeLine { text: pr.text.clone(), color: WHITE }]
        };
        Some((format!("price:{}|{}", pr.text, pr.normal), lines))
    }

    /// Owned games launch; others open their store page (in Steam, or the browser if chosen).
    async fn friends_open(&self, context: &str, game: &DynGame) {
        if game.owned.unwrap_or(false) || game.kind == "nonsteam" {
            self.launch_game(context, Some(game.clone())).await;
            return;
        }
        if !js::is_digits(&game.id, 1, 10) {
            self.send(json!({ "event": "showAlert", "context": context }));
            return;
        }
        if text(self.global.borrow().get("storeOpen")) == "browser" {
            self.send(json!({ "event": "openUrl", "payload": { "url": format!("https://store.steampowered.com/app/{}/", game.id) } }));
            self.send(json!({ "event": "showOk", "context": context }));
        } else {
            self.open_url_for_key(context, &format!("steam://store/{}", game.id)).await;
        }
    }

    /// This app as an Rc (for work started from a plain &self).
    fn self_rc(&self) -> Option<Rc<Self>> {
        SELF.with(|s| s.borrow().as_ref().and_then(|w| w.upgrade()))
    }

    // ------------------------------------------------- global settings arrive

    fn on_global_settings(self: &Rc<Self>, settings: Option<&Value>) {
        let before = self.global.borrow().clone();
        *self.global.borrow_mut() = as_obj(settings);
        let global = self.global.borrow().clone();
        // OpenDeck only tells the plugin when an inspector changes the shared settings, and the
        // other inspectors stay loaded (hidden) with their old copy. Saving them again from the
        // plugin sends the new settings to every inspector. (The first answer is our own request
        // at start.)
        let json = global.to_string();
        if self.global_seen.get() && json != *self.global_relayed.borrow() {
            *self.global_relayed.borrow_mut() = json;
            self.send(json!({ "event": "setGlobalSettings", "context": self.plugin_uuid, "payload": global }));
        }
        self.global_seen.set(true);
        self.global_arrived.set(true);
        self.global_notify.notify_waiters();
        let online = global.get("cdn") != Some(&Value::Bool(false));
        if online && !self.art.allow_cdn.replace(online) {
            self.art.forget_missing(None); // "Look up missing artwork online" was just turned on
            self.redraw_dynamic();
        }
        self.art.allow_cdn.set(online);
        if !self.store_moving.get() && resolve(&self.icon_dir()) != resolve(&self.store.borrow().dir) {
            let dir = self.icon_dir();
            self.store.borrow_mut().change_dir(&dir, false);
            for id in self.store_ids_in_use() {
                self.sync_game(id, None);
            }
        }
        let style = |v: &Value| {
            let s = text(v.get("iconStyle"));
            if s.is_empty() { "cover".to_string() } else { s }
        };
        let restyle = style(&before) != style(&global);
        let field = |v: &Value, k: &str| text(v.get(k));
        if field(&before, "steamApiKey") != field(&global, "steamApiKey") {
            *self.friends.friends_cache.borrow_mut() = None;
            *self.friends.owned_cache.borrow_mut() = None;
            if self.friends.timer.borrow().is_some() {
                self.friends.poll_soon();
                self.refresh_owned();
            }
        }
        let pools = |v: &Value| v.get("pools").filter(|p| truthy(Some(p))).cloned().unwrap_or(Value::Null).to_string();
        if pools(&before) != pools(&global) {
            for action in [POOL_KNOB, POOL_DISPLAY] {
                for k in self.dynamic_contexts(action) {
                    self.render_dynamic(&k, false);
                    self.to_inspector_ctx(action, &k, json!({ "event": "slotChanged" }));
                }
            }
        }
        if field(&before, "priceCountry") != field(&global, "priceCountry") {
            for k in self.dynamic_contexts(FRIENDS_ACTION) {
                self.render_dynamic(&k, false);
            }
        }
        if field(&before, "steamPath") != field(&global, "steamPath") {
            let me = self.clone();
            Self::spawn(async move {
                me.recent.refresh(true).await;
                me.redraw_dynamic();
            });
        } else if restyle {
            self.redraw_dynamic();
        }
    }

    // ------------------------------------------------- property inspector I/O

    async fn on_send_to_plugin(self: &Rc<Self>, msg: Value) {
        let p = as_obj(msg.get("payload"));
        let cmd = text(p.get("cmd"));
        if let Err(e) = self.command(&msg, &p, &cmd).await {
            self.log(&format!("sendToPlugin {cmd} failed: {}", e.message));
            let mut m = Map::new();
            m.insert("event".into(), json!("error"));
            put(&mut m, "cmd", p.get("cmd"));
            put(&mut m, "requestId", p.get("requestId"));
            if let Some(code) = e.code {
                m.insert("code".into(), json!(code));
            }
            m.insert("message".into(), json!(e.message));
            self.to_inspector(&msg, Value::Object(m));
        }
    }

    async fn command(self: &Rc<Self>, msg: &Value, p: &Value, cmd: &str) -> Result<(), CmdError> {
        let context = text(msg.get("context"));
        let reply = |pairs: Vec<(&str, Option<Value>)>| {
            let mut m = Map::new();
            for (k, v) in pairs {
                if let Some(v) = v {
                    m.insert(k.to_string(), v);
                }
            }
            Value::Object(m)
        };
        let req = p.get("requestId").cloned();
        match cmd {
            "library" => {
                let options = as_obj(p.get("options"));
                self.art.allow_cdn.set(options.get("cdn") != Some(&Value::Bool(false)));
                for c in options.get("customApps").and_then(Value::as_array).cloned().unwrap_or_default() {
                    self.register_custom(&text(c.get("id")), &text(c.get("name")));
                }
                let base = self.image_server.start()?;
                let data = self.get_library(&text(options.get("steamPath")), truthy(p.get("refresh"))).await?;
                let mut m = reply(vec![("event", Some(json!("library"))), ("requestId", req), ("base", Some(json!(base)))]);
                if let (Value::Object(m), Value::Object(d)) = (&mut m, data) {
                    m.extend(d);
                }
                self.to_inspector(msg, m);
            }
            "custom" => {
                let options = as_obj(p.get("options"));
                let online = options.get("cdn") != Some(&Value::Bool(false));
                self.art.allow_cdn.set(online);
                let id_text = match p.get("id") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Number(n)) => js::num_text(n.as_f64().unwrap_or(0.0)),
                    Some(other) => text(Some(other)),
                    None => "undefined".into(),
                };
                let Some(game) = self.register_custom(&id_text, "") else {
                    self.to_inspector(msg, json!({ "event": "custom", "id": id_text, "invalid": true }));
                    return Ok(());
                };
                let name = steam::lookup_app(self.http.as_ref(), game.appid, &text(options.get("steamPath")), online).await;
                self.register_custom(&game.id, name.as_deref().unwrap_or(""));
                let has_art = self.art.resolve(&game.key, "thumb").await.is_some();
                self.to_inspector(msg, json!({ "event": "custom", "id": game.id, "name": name, "hasArt": has_art }));
            }
            "customInUse" => {
                let mut ids: Vec<String> = self.custom_in_use.borrow().values().cloned().collect();
                ids.extend(self.all_pools().iter().flat_map(|p| &p.items).filter_map(|g| g.key.strip_prefix('c').map(String::from)));
                ids.sort();
                ids.dedup();
                self.to_inspector(msg, json!({ "event": "customInUse", "ids": ids }));
            }
            "sgdbGame" => {
                // SteamGridDB's record for this title: by Steam app id when there is one, else by name.
                let key = p.get("key").and_then(Value::as_str).unwrap_or("").to_string();
                let mut game = None;
                if truthy(p.get("steamAppId")) {
                    game = self.sgdb.game_for_steam_app(&key, &text(p.get("steamAppId"))).await?;
                }
                if game.is_none() && truthy(p.get("name")) {
                    let found = self.sgdb.search(&key, &text(p.get("name"))).await?;
                    game = found.first().map(|f| json!({ "id": f["id"], "name": f["name"] }));
                }
                self.to_inspector(msg, reply(vec![("event", Some(json!("sgdbGame"))), ("requestId", req), ("game", Some(game.unwrap_or(Value::Null)))]));
            }
            "sgdbSearch" => {
                let key = p.get("key").and_then(Value::as_str).unwrap_or("").to_string();
                let results = self.sgdb.search(&key, &text(p.get("term"))).await?;
                self.to_inspector(msg, reply(vec![("event", Some(json!("sgdbSearch"))), ("requestId", req), ("results", Some(json!(results)))]));
            }
            "sgdbAssets" => {
                let base = self.image_server.start()?;
                let key = p.get("key").and_then(Value::as_str).unwrap_or("").to_string();
                let q = AssetQuery {
                    game_id: p.get("gameId").cloned().unwrap_or(Value::Null),
                    kind: text(p.get("type")),
                    styles: p.get("styles").cloned().unwrap_or(Value::Null),
                    dimensions: p.get("dimensions").cloned().unwrap_or(Value::Null),
                    page: p.get("page").cloned().unwrap_or(Value::Null),
                    nsfw: truthy(p.get("nsfw")),
                    humor: truthy(p.get("humor")),
                };
                let page = self.sgdb.assets(&key, &q).await?;
                let mut m = reply(vec![("event", Some(json!("sgdbAssets"))), ("requestId", req), ("base", Some(json!(base)))]);
                if let (Value::Object(m), Value::Object(d)) = (&mut m, page) {
                    m.extend(d);
                }
                self.to_inspector(msg, m);
            }
            "sgdbImage" => {
                let data_url = self.sgdb.image_data_url(&text(p.get("url"))).await;
                self.to_inspector(msg, reply(vec![("event", Some(json!("sgdbImage"))), ("url", p.get("url").cloned()), ("dataUrl", Some(json!(data_url)))]));
            }
            "image" => {
                let data_url = self.art.resolve_data_url(&js_string(p.get("key")), &js_string(p.get("kind"))).await;
                self.to_inspector(
                    msg,
                    reply(vec![("event", Some(json!("image"))), ("key", p.get("key").cloned()), ("kind", p.get("kind").cloned()), ("dataUrl", Some(json!(data_url)))]),
                );
            }
            "storedIcon" => {
                let entry = self.stored_icon_settings(&text(p.get("key")));
                self.to_inspector(
                    msg,
                    reply(vec![("event", Some(json!("storedIcon"))), ("key", p.get("key").cloned()), ("requestId", req), ("entry", Some(entry.unwrap_or(Value::Null)))]),
                );
            }
            "slotState" => {
                let action = self.ctx_action(&context);
                if action.as_deref() == Some(RECENT_ACTION) && truthy(p.get("refresh")) {
                    self.recent.refresh(true).await;
                } else if action.as_deref() == Some(RECENT_ACTION) && !self.recent.running_now() {
                    self.recent.refresh(false).await;
                }
                let state = self.slot_state(&context).await;
                let mut m = reply(vec![("requestId", req)]);
                if let (Value::Object(m), Value::Object(d)) = (&mut m, state) {
                    m.extend(d);
                }
                self.to_inspector(msg, m);
            }
            "friendList" => {
                let r = self.friends.friend_list(truthy(p.get("refresh"))).await;
                let out = match r {
                    Ok(list) => reply(vec![
                        ("event", Some(json!("friendList"))),
                        ("requestId", req),
                        (
                            "friends",
                            Some(json!(list
                                .iter()
                                .map(|f| json!({ "id": f.p.id, "name": f.p.name, "avatar": f.p.avatar, "state": f.p.state, "gameName": f.p.game_name, "visible": f.p.visible }))
                                .collect::<Vec<_>>())),
                        ),
                    ]),
                    Err(e) => reply(vec![
                        ("event", Some(json!("friendList"))),
                        ("requestId", req),
                        ("friends", Some(json!([]))),
                        ("error", Some(json!({ "code": e.code, "message": e.message }))),
                    ]),
                };
                self.to_inspector(msg, out);
            }
            "storeRegion" => {
                let (currency, error) = match self.web.store_currency().await {
                    Ok(c) => (json!(c), Value::Null),
                    Err(e) => (Value::Null, json!(e.message)),
                };
                self.to_inspector(msg, reply(vec![("event", Some(json!("storeRegion"))), ("requestId", req), ("currency", Some(currency)), ("error", Some(error))]));
            }
            "saveGameIcon" => self.save_game_icon(p),
            "iconFolderInfo" => {
                let t = text(p.get("path")).trim().to_string();
                let target = if t.is_empty() { default_icon_dir() } else { PathBuf::from(t) };
                let target_count = IconStore::new(target.clone()).count();
                let (current, count) = {
                    let mut store = self.store.borrow_mut();
                    (store.dir.clone(), store.count())
                };
                self.to_inspector(
                    msg,
                    reply(vec![
                        ("event", Some(json!("iconFolderInfo"))),
                        ("requestId", req),
                        ("current", Some(json!(steam::path_text(&current)))),
                        ("defaultDir", Some(json!(steam::path_text(&default_icon_dir())))),
                        ("target", Some(json!(steam::path_text(&resolve(&target))))),
                        ("same", Some(json!(resolve(&target) == resolve(&current)))),
                        ("count", Some(json!(count))),
                        ("targetCount", Some(json!(target_count))),
                    ]),
                );
            }
            "iconFolderMove" => {
                self.store_moving.set(true);
                let t = text(p.get("path")).trim().to_string();
                let target = if t.is_empty() { default_icon_dir() } else { PathBuf::from(t) };
                let (moved, failed) = self.store.borrow_mut().change_dir(&target, truthy(p.get("move")));
                self.store_moving.set(false);
                let dir = steam::path_text(&self.store.borrow().dir);
                self.to_inspector(
                    msg,
                    reply(vec![
                        ("event", Some(json!("iconFolderMoved"))),
                        ("requestId", req),
                        ("dir", Some(json!(dir))),
                        ("moved", Some(json!(moved))),
                        ("failed", Some(json!(failed))),
                    ]),
                );
                for id in self.store_ids_in_use() {
                    self.sync_game(id, None);
                }
            }
            _ => {}
        }
        Ok(())
    }

    // ------------------------------------------------------------- key events

    fn on_will_appear(self: &Rc<Self>, msg: &Value) {
        let context = text(msg.get("context"));
        let action = text(msg.get("action"));
        let settings = as_obj(js::path(msg, &["payload", "settings"]));
        let controller = {
            let c = text(js::path(msg, &["payload", "controller"]));
            if c.is_empty() { "Keypad".to_string() } else { c }
        };
        let serial = self.next_serial.get();
        self.next_serial.set(serial + 1);
        {
            let mut contexts = self.contexts.borrow_mut();
            let (panel_open, held) = contexts.get(&context).map(|p| (p.panel_open, p.held.clone())).unwrap_or((false, None));
            contexts.insert(context.clone(), KeyCtx { panel_open, held, ..KeyCtx::new(serial, action.clone(), settings.clone(), true) });
        }
        if is_provider(&action) {
            // Knob screens show just the picture (no title): set the layout too, since knobs added
            // before the layout changed keep the one they were created with.
            if controller == "Encoder" && (action == POOL_KNOB || action == POOL_DISPLAY) {
                self.send(json!({ "event": "setFeedbackLayout", "context": context, "payload": { "layout": "layouts/pool.json" } }));
            }
            if action == FRIENDS_ACTION {
                self.update_friend_watch();
            }
            self.sync_provider_polling(&action);
            if self.library.borrow().data.is_some() {
                self.render_dynamic(&context, true);
                return;
            }
            // Just started: the key still has its picture from last time. Find out what belongs on
            // it first, instead of putting the default image there for a moment.
            let me = self.clone();
            Self::spawn(async move {
                me.ensure_library().await;
                if action == RECENT_ACTION {
                    me.recent.refresh(false).await;
                }
                me.render_dynamic(&context, false);
            });
            return;
        }
        self.note_assignment(&context, &settings);
        self.apply_icon(&context, true);
        let sel_key = text(js::path(&settings, &["selected", "key"]));
        let id = icon_id(&sel_key);
        let entry = id.as_ref().and_then(|id| self.store.borrow_mut().get(id));
        // A button that follows its game's saved icon, and missed a change while it was off screen.
        let synced_at = js::num_or0(settings.get("iconSyncedAt"));
        if let (Some(e), Some(id)) = (&entry, &id) {
            if synced_at != 0.0 && e.updated > synced_at {
                self.sync_game(id.clone(), None);
                return;
            }
        }
        // Buttons from before icons were saved per game: their custom icon becomes the saved one,
        // unless another button already saved one for that game. A built-in style doesn't count: it
        // may only differ because the default was changed after the button was set up.
        if let (Some(id), None) = (&id, &entry) {
            if matches!(text(settings.get("iconStyle")).as_str(), "custom" | "sgdb" | "saved") && truthy(settings.get("icon")) {
                let name = text(js::path(&settings, &["selected", "name"]));
                self.store.borrow_mut().save(id, &name, &text(settings.get("icon")), Some(&Self::meta_of(&settings)));
            }
        }
    }

    fn on_will_disappear(self: &Rc<Self>, msg: &Value) {
        let context = text(msg.get("context"));
        let removed = self.contexts.borrow_mut().shift_remove(&context);
        if self.panel_context.borrow().as_deref() == Some(context.as_str()) {
            *self.panel_context.borrow_mut() = None;
        }
        if let Some(c) = removed {
            if c.action == FRIENDS_ACTION {
                self.update_friend_watch();
            }
            if is_provider(&c.action) {
                self.sync_provider_polling(&c.action);
            }
        }
    }

    fn on_did_receive_settings(self: &Rc<Self>, msg: &Value) {
        let context = text(msg.get("context"));
        let new_settings = as_obj(js::path(msg, &["payload", "settings"]));
        let (action, before) = {
            let mut contexts = self.contexts.borrow_mut();
            let serial = self.next_serial.get();
            let c = contexts.entry(context.clone()).or_insert_with(|| {
                self.next_serial.set(serial + 1);
                KeyCtx::new(serial, text(msg.get("action")), json!({}), false)
            });
            let before = std::mem::replace(&mut c.settings, new_settings.clone());
            (c.action.clone(), before)
        };
        if is_provider(&action) {
            if action == FRIENDS_ACTION {
                self.update_friend_watch();
            }
            // A new slot picked while the panel is open: hold the game now in that slot instead.
            let (open, held_key) = self
                .contexts
                .borrow()
                .get(&context)
                .map(|c| (c.panel_open, c.held.clone().flatten().map(|g| g.key).unwrap_or_default()))
                .unwrap_or_default();
            if open {
                let now = self.entry(&context);
                if now.as_ref().map(|g| g.key.clone()).unwrap_or_default() != held_key {
                    if let Some(c) = self.contexts.borrow_mut().get_mut(&context) {
                        c.held = Some(now);
                    }
                    self.to_inspector(msg, json!({ "event": "slotChanged" }));
                }
            }
            self.render_dynamic(&context, false);
            return;
        }
        self.note_assignment(&context, &new_settings);
        self.apply_icon(&context, false);
        self.on_launch_icon_change(&context, &before, &new_settings);
    }

    /// Handles one message from OpenDeck.
    pub fn on_message(self: &Rc<Self>, msg: Value) {
        let event = text(msg.get("event"));
        match event.as_str() {
            "willAppear" => self.on_will_appear(&msg),
            "willDisappear" => self.on_will_disappear(&msg),
            "didReceiveSettings" => self.on_did_receive_settings(&msg),
            "didReceiveGlobalSettings" => self.on_global_settings(js::path(&msg, &["payload", "settings"])),
            "deviceDidConnect" | "deviceDidDisconnect" => self.on_devices_changed(),
            "keyDown" => {
                let me = self.clone();
                Self::spawn(async move { me.on_key_down(msg).await });
            }
            "dialRotate" => self.on_dial_rotate(&msg),
            "dialDown" => {
                let me = self.clone();
                Self::spawn(async move { me.on_dial_press(msg, "press").await });
            }
            "touchTap" => {
                let me = self.clone();
                Self::spawn(async move { me.on_dial_press(msg, "touch").await });
            }
            "propertyInspectorDidAppear" => {
                let context = text(msg.get("context"));
                // Another key's inspector may not have reported closing: treat it as closed.
                let prev = self.panel_context.borrow().clone();
                if let Some(prev) = prev.filter(|p| *p != context) {
                    self.release_dynamic(&prev);
                }
                *self.panel_context.borrow_mut() = Some(context.clone());
                self.hold_dynamic(&context);
                // OpenDeck keeps inspectors loaded while hidden, so tell this one it is being shown again.
                self.to_inspector(&msg, json!({ "event": "panelShown" }));
            }
            "propertyInspectorDidDisappear" => {
                let context = text(msg.get("context"));
                if self.panel_context.borrow().as_deref() == Some(context.as_str()) {
                    *self.panel_context.borrow_mut() = None;
                }
                self.release_dynamic(&context);
            }
            "sendToPlugin" => {
                let me = self.clone();
                Self::spawn(async move { me.on_send_to_plugin(msg).await });
            }
            _ => {}
        }
    }

    /// Every 10 seconds: checks the saved-icons folder for files changed by hand, and keeps the
    /// list of owned games up to date while a Launch Friends key is on screen.
    fn start_regular_checks(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        Self::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_secs(10));
            iv.tick().await;
            loop {
                iv.tick().await;
                let Some(me) = w.upgrade() else { return };
                if me.friends.timer.borrow().is_some() {
                    me.refresh_owned(); // answered from memory for half an hour
                }
                if me.store_moving.get() {
                    continue;
                }
                let changed = me.store.borrow_mut().scan();
                for id in changed {
                    me.sync_game(id, None);
                }
            }
        });
    }
}

thread_local! {
    static SELF: RefCell<Option<std::rc::Weak<App>>> = const { RefCell::new(None) };
}

/// `String(v)`.
fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => js::num_text(n.as_f64().unwrap_or(0.0)),
        Some(Value::Bool(b)) => b.to_string(),
        Some(other) => other.to_string(),
    }
}

/// A name made comparable: no accents, case or punctuation.
pub fn norm_name(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let folded: String = s.nfkd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect::<String>().to_lowercase();
    let replaced: String = folded
        .chars()
        .map(|c| if "\u{2122}\u{00ae}\u{00a9}:'\u{2019}\"-_.,!?&".contains(c) { ' ' } else { c })
        .collect();
    replaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Command-line arguments: -port <n> -pluginUUID <id> -registerEvent <name> -info <json>
pub struct Args {
    pub port: String,
    pub plugin_uuid: String,
    pub register_event: String,
}

pub fn parse_args(argv: &[String]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut i = 1;
    while i < argv.len() {
        let k = argv[i].trim_start_matches('-').to_string();
        out.insert(k, argv.get(i + 1).cloned().unwrap_or_default());
        i += 2;
    }
    out
}

/// Connects to OpenDeck and handles events until it goes away.
pub async fn run(args: Args) {
    let url = format!("ws://127.0.0.1:{}", args.port);
    let ws = match tokio_tungstenite::connect_async(&url).await {
        Ok((ws, _)) => ws,
        Err(e) => {
            eprintln!("websocket error {e}");
            return;
        }
    };
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let app = App::new(tx, args.plugin_uuid.clone());
    SELF.with(|s| *s.borrow_mut() = Some(Rc::downgrade(&app)));

    let writer = tokio::task::spawn_local(async move {
        while let Some(text) = rx.recv().await {
            if sink.send(tokio_tungstenite::tungstenite::Message::text(text)).await.is_err() {
                break;
            }
        }
    });

    app.send(json!({ "event": args.register_event, "uuid": args.plugin_uuid }));
    app.send(json!({ "event": "getGlobalSettings", "context": args.plugin_uuid }));
    app.start_regular_checks();

    while let Some(frame) = stream.next().await {
        let frame = match frame {
            Ok(f) => f,
            Err(e) => {
                eprintln!("websocket error {e}");
                break;
            }
        };
        let raw = match frame {
            tokio_tungstenite::tungstenite::Message::Text(t) => t.to_string(),
            tokio_tungstenite::tungstenite::Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
            tokio_tungstenite::tungstenite::Message::Close(_) => break,
            _ => continue,
        };
        let Ok(msg) = serde_json::from_str::<Value>(&raw) else { continue };
        let app2 = app.clone();
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || app2.on_message(msg))).is_err() {
            eprintln!("[steam-buttons] an event handler failed");
        }
    }
    app.picks.flush();
    writer.abort();
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::http::fake::FakeHttp;

    struct Harness {
        app: Rc<App>,
        rx: mpsc::UnboundedReceiver<String>,
    }

    impl Harness {
        fn new() -> Self {
            let (tx, rx) = mpsc::unbounded_channel();
            let dir = std::env::temp_dir().join(format!("sb-app-{}", js::random_hex(6)));
            let app = App::with_http(tx, "plugin-uuid".into(), Rc::new(FakeHttp::default()), dir.clone());
            *app.store.borrow_mut() = IconStore::new(dir.join("icons"));
            SELF.with(|s| *s.borrow_mut() = Some(Rc::downgrade(&app)));
            Harness { app, rx }
        }
        /// The icons folder, for global settings: without it, the real one would be used.
        fn icons(&self) -> String {
            self.app.store.borrow().dir.to_str().unwrap().to_string()
        }
        fn sent(&mut self) -> Vec<Value> {
            let mut out = vec![];
            while let Ok(m) = self.rx.try_recv() {
                out.push(serde_json::from_str(&m).unwrap());
            }
            out
        }
    }

    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    fn run_local(f: impl std::future::Future<Output = ()>) {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&rt, f);
    }

    #[test]
    fn launch_keys_set_their_icon_and_open_their_url() {
        unsafe { std::env::set_var("STEAMBUTTONS_DRY_RUN", "1") };
        run_local(async {
            let mut h = Harness::new();
            let icon = crate::keyicon::to_jpeg_data_url(&vec![9u8; 4 * 4 * 3], 4, 4);
            h.app.on_message(json!({ "event": "willAppear", "action": LAUNCH_ACTION, "context": "k1",
                "payload": { "settings": { "url": "steam://run/220", "icon": icon, "iconStyle": "cover", "selected": { "key": "s220", "name": "HL2" } } } }));
            let sent = h.sent();
            assert_eq!(sent[0]["event"], "setImage");
            assert_eq!(sent[0]["payload"]["image"], json!(icon));
            h.app.on_message(json!({ "event": "keyDown", "action": LAUNCH_ACTION, "context": "k1", "payload": { "settings": {} } }));
            settle().await;
            let sent = h.sent();
            assert!(sent.iter().any(|m| m["event"] == "showOk" && m["context"] == "k1"));
            // No usable URL: an alert.
            h.app.on_message(json!({ "event": "willAppear", "action": LAUNCH_ACTION, "context": "k2", "payload": { "settings": { "url": "http://x" } } }));
            h.app.on_message(json!({ "event": "keyDown", "action": LAUNCH_ACTION, "context": "k2", "payload": {} }));
            settle().await;
            assert!(h.sent().iter().any(|m| m["event"] == "showAlert" && m["context"] == "k2"));
            // Icon removed: the key goes back to its default image.
            h.app.on_message(json!({ "event": "didReceiveSettings", "action": LAUNCH_ACTION, "context": "k1", "payload": { "settings": { "url": "steam://run/220" } } }));
            let sent = h.sent();
            assert_eq!(sent[0], json!({ "event": "setImage", "context": "k1", "payload": { "target": 0 } }));
        });
    }

    #[test]
    fn custom_icons_are_saved_per_game_and_shared() {
        run_local(async {
            let mut h = Harness::new();
            let a = crate::keyicon::to_jpeg_data_url(&vec![200u8; 8 * 8 * 3], 8, 8);
            let sel = json!({ "key": "s220", "name": "Half-Life 2" });
            h.app.on_message(json!({ "event": "willAppear", "action": LAUNCH_ACTION, "context": "k1", "payload": { "settings": { "selected": sel, "iconStyle": "cover" } } }));
            h.app.on_message(json!({ "event": "willAppear", "action": LAUNCH_ACTION, "context": "k2", "payload": { "settings": { "selected": sel, "iconStyle": "cover" } } }));
            h.sent();
            h.app.on_message(json!({ "event": "didReceiveSettings", "action": LAUNCH_ACTION, "context": "k1",
                "payload": { "settings": { "selected": sel, "iconStyle": "fit", "icon": a } } }));
            settle().await;
            assert!(h.app.store.borrow_mut().has("steam:220"));
            let sent = h.sent();
            let follow = sent.iter().find(|m| m["event"] == "setSettings" && m["context"] == "k2").expect("the other button follows");
            assert_eq!(follow["payload"]["iconStyle"], "fit");
            assert_eq!(follow["payload"]["icon"], json!(a));
            assert!(!sent.iter().any(|m| m["event"] == "setSettings" && m["context"] == "k1"));
        });
    }

    #[test]
    fn global_settings_are_relayed_to_every_inspector() {
        run_local(async {
            let mut h = Harness::new();
            h.app.on_message(json!({ "event": "didReceiveGlobalSettings", "payload": { "settings": { "a": 1 } } }));
            assert!(h.sent().is_empty(), "the answer to our own request is not echoed");
            h.app.on_message(json!({ "event": "didReceiveGlobalSettings", "payload": { "settings": { "a": 2 } } }));
            assert_eq!(h.sent()[0], json!({ "event": "setGlobalSettings", "context": "plugin-uuid", "payload": { "a": 2 } }));
            h.app.on_message(json!({ "event": "didReceiveGlobalSettings", "payload": { "settings": { "a": 2 } } }));
            assert!(h.sent().iter().all(|m| m["event"] != "setGlobalSettings"));
        });
    }

    #[test]
    fn pool_knobs_turn_and_tell_their_inspector() {
        run_local(async {
            let mut h = Harness::new();
            h.app.on_message(json!({ "event": "didReceiveGlobalSettings", "payload": { "settings": { "pools": [
                { "id": "p1", "name": "Multi", "items": [{ "key": "s10", "name": "Ten" }, { "key": "s20", "name": "Twenty" }] }] } } }));
            h.app.on_message(json!({ "event": "willAppear", "action": POOL_KNOB, "context": "knob", "payload": { "controller": "Encoder", "settings": { "pool": "p1" } } }));
            settle().await;
            let sent = h.sent();
            assert!(sent.iter().any(|m| m["event"] == "setFeedbackLayout"));
            h.app.on_message(json!({ "event": "dialRotate", "action": POOL_KNOB, "context": "knob", "payload": { "ticks": 1 } }));
            settle().await;
            let sent = h.sent();
            assert!(sent.iter().any(|m| m["event"] == "sendToPropertyInspector" && m["payload"]["event"] == "slotChanged"));
            let pool = h.app.pool_of(&json!({ "pool": "p1" })).unwrap();
            assert_eq!(h.app.picks.current(&pool, None).unwrap().key, "s20");
            // A knob without a pool shows an alert when turned.
            h.app.on_message(json!({ "event": "willAppear", "action": POOL_KNOB, "context": "k2", "payload": { "controller": "Encoder", "settings": {} } }));
            h.app.on_message(json!({ "event": "dialRotate", "action": POOL_KNOB, "context": "k2", "payload": { "ticks": 1 } }));
            assert!(h.sent().iter().any(|m| m["event"] == "showAlert" && m["context"] == "k2"));
        });
    }

    /// Settings for one pool with one installed game, in a Steam folder without any artwork.
    fn pool_of_one(h: &Harness) -> PathBuf {
        let root = steam::tests::temp_tree(&[
            ("steamapps/libraryfolders.vdf", b"\"libraryfolders\" {}"),
            ("steamapps/appmanifest_10.acf", b"\"AppState\" { \"appid\" \"10\" \"name\" \"Ten\" \"StateFlags\" \"4\" }"),
        ]);
        h.app.on_message(json!({ "event": "didReceiveGlobalSettings", "payload": { "settings": {
            "steamPath": root.to_str().unwrap(), "iconFolder": h.icons(), "pools": [{ "id": "p1", "items": [{ "key": "s10", "name": "Ten" }, { "key": "c77", "name": "Typed in" }] }] } } }));
        root
    }

    fn add_artwork(root: &std::path::Path) {
        let dir = root.join("appcache/librarycache/10");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("library_600x900.jpg"), crate::keyicon::tests::png(60, 90, |_, _| [200, 30, 30, 255])).unwrap();
    }

    /// The next `n` pictures put on a key: true for a picture, false for "back to the default image".
    /// Waits for them, but not for ever.
    async fn pictures(h: &mut Harness, context: &str, n: usize) -> Vec<bool> {
        let mut out = vec![];
        let deadline = Instant::now() + Duration::from_secs(5);
        while out.len() < n && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
            out.extend(h.sent().iter().filter(|m| m["event"] == "setImage" && m["context"] == context).map(|m| m["payload"].get("image").is_some()));
        }
        out
    }

    #[test]
    fn a_pool_key_gets_its_icon_before_any_panel_was_opened() {
        run_local(async {
            let mut h = Harness::new();
            let root = pool_of_one(&h);
            add_artwork(&root);
            h.app.on_message(json!({ "event": "willAppear", "action": POOL_DISPLAY, "context": "k1", "payload": { "settings": {} } }));
            assert_eq!(pictures(&mut h, "k1", 1).await, [true]);
            std::fs::remove_dir_all(root).ok();
        });
    }

    #[test]
    fn artwork_that_turns_up_later_still_gets_on_the_key() {
        run_local(async {
            let mut h = Harness::new();
            let root = pool_of_one(&h);
            h.app.on_message(json!({ "event": "willAppear", "action": POOL_DISPLAY, "context": "k1", "payload": { "settings": {} } }));
            assert_eq!(pictures(&mut h, "k1", 1).await, [false], "nothing to show yet");
            add_artwork(&root); // Steam has downloaded it
            assert_eq!(pictures(&mut h, "k1", 1).await, [true], "found without anyone touching the key");
            std::fs::remove_dir_all(root).ok();
        });
    }

    #[test]
    fn opening_the_panel_of_a_key_without_a_picture_looks_for_artwork_again() {
        run_local(async {
            let mut h = Harness::new();
            let root = pool_of_one(&h);
            h.app.on_message(json!({ "event": "willAppear", "action": POOL_DISPLAY, "context": "k1", "payload": { "settings": {} } }));
            assert_eq!(pictures(&mut h, "k1", 1).await, [false]);
            tokio::time::sleep(Duration::from_millis(600)).await; // it has stopped looking by itself
            add_artwork(&root);
            h.app.on_message(json!({ "event": "sendToPlugin", "action": POOL_DISPLAY, "context": "k1", "payload": { "cmd": "slotState", "requestId": 1 } }));
            assert_eq!(pictures(&mut h, "k1", 1).await, [true]);
            std::fs::remove_dir_all(root).ok();
        });
    }

    #[test]
    fn a_device_coming_or_going_sends_every_picture_again() {
        run_local(async {
            let mut h = Harness::new();
            let root = pool_of_one(&h);
            add_artwork(&root);
            let icon = crate::keyicon::to_jpeg_data_url(&vec![9u8; 4 * 4 * 3], 4, 4);
            h.app.on_message(json!({ "event": "willAppear", "action": LAUNCH_ACTION, "context": "k1", "payload": { "settings": { "icon": icon } } }));
            h.app.on_message(json!({ "event": "willAppear", "action": LAUNCH_ACTION, "context": "plain", "payload": { "settings": {} } }));
            h.app.on_message(json!({ "event": "willAppear", "action": POOL_DISPLAY, "context": "k2", "payload": { "settings": {} } }));
            settle().await;
            h.sent();
            for event in ["deviceDidConnect", "deviceDidDisconnect"] {
                for context in ["k1", "k2"] {
                    h.app.on_message(json!({ "event": event, "device": "sd-1" }));
                    assert_eq!(pictures(&mut h, context, DEVICE_REDRAW_MS.len()).await, [true; DEVICE_REDRAW_MS.len()]);
                }
                h.app.on_message(json!({ "event": event, "device": "sd-1" }));
                settle().await;
                settle().await;
                assert!(!h.sent().iter().any(|m| m["context"] == "plain"), "an icon chosen in OpenDeck is left alone");
            }
            std::fs::remove_dir_all(root).ok();
        });
    }

    #[test]
    fn a_slow_picture_does_not_replace_a_newer_one() {
        run_local(async {
            let (tx, rx) = mpsc::unbounded_channel();
            let dir = std::env::temp_dir().join(format!("sb-app-{}", js::random_hex(6)));
            let app = App::with_http(tx, "plugin-uuid".into(), Rc::new(FakeHttp { delay_ms: 60, ..Default::default() }), dir.clone());
            *app.store.borrow_mut() = IconStore::new(dir.join("icons"));
            let mut h = Harness { app, rx };
            let root = pool_of_one(&h);
            h.app.on_message(json!({ "event": "willAppear", "action": POOL_DISPLAY, "context": "k1", "payload": { "settings": {} } }));
            tokio::time::sleep(Duration::from_millis(20)).await; // Steam's servers are being asked for artwork
            let icon = crate::keyicon::to_jpeg_data_url(&vec![9u8; 4 * 4 * 3], 4, 4);
            h.app.on_message(json!({ "event": "sendToPlugin", "action": POOL_DISPLAY, "context": "k1", "payload": {
                "cmd": "saveGameIcon", "game": { "key": "s10", "name": "Ten" }, "settings": { "iconStyle": "custom", "icon": icon } } }));
            assert_eq!(pictures(&mut h, "k1", 1).await, [true]);
            tokio::time::sleep(Duration::from_millis(400)).await;
            assert!(!h.sent().iter().any(|m| m["event"] == "setImage"), "the answer \"no artwork\" came too late to matter");
            std::fs::remove_dir_all(root).ok();
            std::fs::remove_dir_all(dir).ok();
        });
    }

    #[test]
    fn a_new_default_style_does_not_turn_older_buttons_into_custom_ones() {
        run_local(async {
            let h = Harness::new();
            h.app.on_message(json!({ "event": "didReceiveGlobalSettings", "payload": { "settings": { "iconStyle": "fit", "iconFolder": h.icons() } } }));
            let icon = crate::keyicon::to_jpeg_data_url(&vec![9u8; 4 * 4 * 3], 4, 4);
            for (context, id, style) in [("k1", "s1", "cover"), ("k2", "s2", "custom")] {
                h.app.on_message(json!({ "event": "willAppear", "action": LAUNCH_ACTION, "context": context,
                    "payload": { "settings": { "selected": { "key": id, "name": "Game" }, "iconStyle": style, "icon": icon } } }));
            }
            assert!(!h.app.store.borrow_mut().has("steam:1"));
            assert!(h.app.store.borrow_mut().has("steam:2"));
        });
    }

    #[test]
    fn an_open_panel_holds_the_first_game_that_turns_up() {
        run_local(async {
            let h = Harness::new();
            let entry = |key: &str| crate::recent::RecentEntry {
                key: key.into(),
                name: key.into(),
                t: 1.0,
                game: Game { key: key.into(), kind: "steam".into(), id: key[1..].into(), name: key.into(), installed: true, appid: 10, icon: String::new() },
            };
            let shown = || h.app.dynamic_game("r1").map(|g| g.key);
            h.app.on_message(json!({ "event": "willAppear", "action": RECENT_ACTION, "context": "r1", "payload": { "settings": {} } }));
            h.app.on_message(json!({ "event": "propertyInspectorDidAppear", "action": RECENT_ACTION, "context": "r1" }));
            assert_eq!(shown(), None);
            *h.app.recent.list.borrow_mut() = vec![entry("s10")];
            assert_eq!(shown().as_deref(), Some("s10"));
            *h.app.recent.list.borrow_mut() = vec![entry("s20"), entry("s10")];
            assert_eq!(shown().as_deref(), Some("s10"), "held while the panel is open");
            h.app.on_message(json!({ "event": "propertyInspectorDidDisappear", "action": RECENT_ACTION, "context": "r1" }));
            assert_eq!(shown().as_deref(), Some("s20"));
        });
    }

    #[test]
    fn typed_in_games_in_a_pool_count_as_used() {
        run_local(async {
            let mut h = Harness::new();
            let root = pool_of_one(&h);
            h.app.on_message(json!({ "event": "sendToPlugin", "action": LAUNCH_ACTION, "context": "k1", "payload": { "cmd": "customInUse" } }));
            settle().await;
            assert!(h.sent().iter().any(|m| m["payload"] == json!({ "event": "customInUse", "ids": ["77"] })));
            std::fs::remove_dir_all(root).ok();
        });
    }

    #[test]
    fn inspector_commands_answer_with_their_request_id() {
        run_local(async {
            let mut h = Harness::new();
            h.app.on_message(json!({ "event": "sendToPlugin", "action": LAUNCH_ACTION, "context": "k1", "payload": { "cmd": "storedIcon", "key": "s1", "requestId": 7 } }));
            h.app.on_message(json!({ "event": "sendToPlugin", "action": LAUNCH_ACTION, "context": "k1", "payload": { "cmd": "sgdbSearch", "key": "bad", "term": "x", "requestId": 8 } }));
            h.app.on_message(json!({ "event": "sendToPlugin", "action": LAUNCH_ACTION, "context": "k1", "payload": { "cmd": "custom", "id": "abc" } }));
            settle().await;
            let sent = h.sent();
            let stored = sent.iter().find(|m| m["payload"]["event"] == "storedIcon").unwrap();
            assert_eq!(stored["payload"], json!({ "event": "storedIcon", "key": "s1", "requestId": 7, "entry": null }));
            let err = sent.iter().find(|m| m["payload"]["event"] == "error").unwrap();
            assert_eq!(err["payload"]["code"], "no_key");
            assert_eq!(err["payload"]["requestId"], 8);
            let custom = sent.iter().find(|m| m["payload"]["event"] == "custom").unwrap();
            assert_eq!(custom["payload"], json!({ "event": "custom", "id": "abc", "invalid": true }));
        });
    }

    #[test]
    fn names_compare_without_accents_or_punctuation() {
        assert_eq!(norm_name("Pokémon®: Let's Go!"), "pokemon let s go");
        assert_eq!(norm_name("  A__B  "), "a b");
    }
}
