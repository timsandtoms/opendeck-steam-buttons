//! Steam Web API and store lookups for the Launch Friends action.
//!
//! Steam doesn't keep friends' live status on disk, so it comes from Steam's servers, with the
//! person's own Steam Web API key (steamcommunity.com/dev/apikey). Only these hosts are ever
//! contacted, and the key is only sent to api.steampowered.com:
//!   api.steampowered.com      friend list, friends' status and current game, owned games
//!   store.steampowered.com    prices (no key)
//!   avatars.*steamstatic.com  friends' avatars (no key)
//!
//! Rate limits. Steam allows 100,000 Web API calls a day per key; the store's price lookups have
//! no published limit but start refusing at roughly 200 per 5 minutes. The plugin keeps well
//! below both, whatever else happens:
//!   Web API   at most 30 calls a minute and 20,000 a day; after a "slow down" answer, none for
//!             2 minutes (doubling up to 30 while Steam keeps refusing)
//!   store     at most 30 lookups per 5 minutes, at least a second apart; none for 10 minutes
//!             after a "slow down" answer

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use serde_json::Value;

use crate::http::{Http, Resp};
use crate::images::Art;
use crate::js;

const HOSTS: [&str; 7] = [
    "api.steampowered.com",
    "store.steampowered.com",
    "avatars.steamstatic.com",
    "avatars.akamai.steamstatic.com",
    "avatars.cloudflare.steamstatic.com",
    "avatars.fastly.steamstatic.com",
    "steamcdn-a.akamaihd.net",
];
const MAX_BYTES: usize = 4 * 1024 * 1024;
const API_PER_MINUTE: usize = 30;
const API_PER_DAY: u32 = 20000;
const STORE_PER_WINDOW: usize = 30;
const STORE_WINDOW_MS: f64 = 5.0 * 60.0 * 1000.0;
const STORE_GAP_MS: f64 = 1000.0;
const STORE_COOL_MS: f64 = 10.0 * 60.0 * 1000.0;

#[derive(Debug, Clone, PartialEq)]
pub struct WebError {
    pub code: String,
    pub message: String,
}

fn werr(code: &str, message: &str) -> WebError {
    WebError { code: code.into(), message: message.into() }
}

fn rate_error(message: &str) -> WebError {
    werr("rate", message)
}

pub fn key_ok(key: &str) -> bool {
    let k = key.trim();
    k.len() == 32 && k.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn id_ok(id: &str) -> bool {
    js::is_digits(id, 17, 17)
}

/// A friend's profile and status.
#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub avatar: String,
    /// 0 offline, 1 online, 2 busy, 3 away, 4 snooze, 5 trade, 6 play
    pub state: i64,
    pub game_id: String,
    pub game_name: String,
    pub visible: bool,
}

/// A store price.
#[derive(Debug, Clone, PartialEq)]
pub struct Price {
    pub text: String,
    pub free: bool,
    pub discount: f64,
    /// The price before the discount, when on sale.
    pub normal: String,
}

struct ApiState {
    minute: Vec<f64>,
    day_start: f64,
    day: u32,
    until: f64,
    backoff: f64,
}

struct StoreState {
    window: Vec<f64>,
    last: f64,
    until: f64,
}

pub struct SteamWeb {
    http: Rc<dyn Http>,
    now: Box<dyn Fn() -> f64>,
    api: RefCell<ApiState>,
    store: RefCell<StoreState>,
    currency: RefCell<Option<(f64, Option<String>)>>,
}

fn json_err() -> WebError {
    werr("bad_json", "Steam sent something unexpected.")
}

impl SteamWeb {
    pub fn new(http: Rc<dyn Http>) -> Self {
        Self::with_clock(http, Box::new(js::now_ms))
    }

    pub fn with_clock(http: Rc<dyn Http>, now: Box<dyn Fn() -> f64>) -> Self {
        SteamWeb {
            http,
            now,
            api: RefCell::new(ApiState { minute: vec![], day_start: 0.0, day: 0, until: 0.0, backoff: 0.0 }),
            store: RefCell::new(StoreState { window: vec![], last: 0.0, until: 0.0 }),
            currency: RefCell::new(None),
        }
    }

    /// Counts a Web API call, or refuses it when it would go over the plugin's limits.
    fn take_api(&self) -> Result<(), WebError> {
        let t = (self.now)();
        let mut a = self.api.borrow_mut();
        if t < a.until {
            return Err(rate_error("Steam asked the plugin to slow down; trying again in a few minutes."));
        }
        if t - a.day_start > 24.0 * 3600.0 * 1000.0 {
            a.day_start = t;
            a.day = 0;
        }
        a.minute.retain(|x| t - x < 60000.0);
        if a.minute.len() >= API_PER_MINUTE {
            return Err(rate_error("Too many requests this minute; waiting a moment."));
        }
        if a.day >= API_PER_DAY {
            return Err(rate_error("Today\u{2019}s request limit for the Steam Web API key was reached."));
        }
        a.minute.push(t);
        a.day += 1;
        Ok(())
    }

    /// Counts a store lookup, waiting for the gap between lookups, or refuses it.
    async fn take_store(&self) -> Result<(), WebError> {
        let mut t = (self.now)();
        let wait = {
            let mut s = self.store.borrow_mut();
            if t < s.until {
                return Err(rate_error("The Steam store asked the plugin to slow down; prices are paused for a few minutes."));
            }
            s.window.retain(|x| t - x < STORE_WINDOW_MS);
            if s.window.len() >= STORE_PER_WINDOW {
                return Err(rate_error("Too many price lookups in the last few minutes."));
            }
            let wait = s.last + STORE_GAP_MS - t;
            if wait > 0.0 {
                s.last = t + wait;
            } else {
                s.last = t;
            }
            wait
        };
        if wait > 0.0 {
            tokio::time::sleep(std::time::Duration::from_millis(wait as u64)).await;
            t = (self.now)();
        }
        self.store.borrow_mut().window.push(t);
        Ok(())
    }

    async fn get(&self, url: &str, timeout_ms: u64) -> Result<Resp, WebError> {
        let u = url::Url::parse(url).map_err(|_| werr("error", "bad url"))?;
        if u.scheme() != "https" || !u.host_str().is_some_and(|h| HOSTS.contains(&h)) {
            return Err(werr("error", "host not allowed"));
        }
        let headers = [("User-Agent", "steam-buttons-opendeck".to_string())];
        self.http.get(url, &headers, timeout_ms, MAX_BYTES).await.map_err(|e| werr("error", &e.to_string()))
    }

    async fn json(&self, url: &str) -> Result<Value, WebError> {
        let is_api = url.starts_with("https://api.steampowered.com/");
        if is_api {
            self.take_api()?;
        } else {
            self.take_store().await?;
        }
        let r = self.get(url, 12000).await?;
        if r.status == 429 || (!is_api && r.status == 403) {
            if is_api {
                let mut a = self.api.borrow_mut();
                a.backoff = (30.0 * 60000.0f64).min(if a.backoff > 0.0 { a.backoff * 2.0 } else { 2.0 * 60000.0 });
                a.until = (self.now)() + a.backoff;
            } else {
                self.store.borrow_mut().until = (self.now)() + STORE_COOL_MS;
            }
        } else if is_api && r.status == 200 {
            self.api.borrow_mut().backoff = 0.0;
        }
        if !is_api && (r.status == 429 || r.status == 403) {
            return Err(rate_error("The Steam store asked the plugin to slow down; prices are paused for a few minutes."));
        }
        if r.status == 401 || r.status == 403 {
            return Err(if r.status == 403 {
                werr("bad_key", "Steam rejected the Web API key.")
            } else {
                werr("private", "Steam didn\u{2019}t allow that (is the friend list private?).")
            });
        }
        if r.status == 429 {
            return Err(werr("rate", "Steam asked to slow down. Trying again later."));
        }
        if r.status != 200 {
            return Err(werr("http", &format!("Steam answered {}.", r.status)));
        }
        serde_json::from_slice(&r.body).map_err(|_| json_err())
    }

    fn no_key() -> WebError {
        werr("no_key", "No valid Steam Web API key.")
    }

    /// SteamID64s of the account's friends.
    pub async fn friend_ids(&self, key: &str, steam_id: &str) -> Result<Vec<String>, WebError> {
        if !key_ok(key) {
            return Err(Self::no_key());
        }
        let j = self
            .json(&format!("https://api.steampowered.com/ISteamUser/GetFriendList/v1/?key={}&steamid={steam_id}&relationship=friend", key.trim()))
            .await?;
        let list = js::path(&j, &["friendslist", "friends"]).and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(list.iter().map(|f| js::text(f.get("steamid"))).filter(|id| id_ok(id)).collect())
    }

    /// Profiles (name, avatar, status, current game) for any number of SteamID64s.
    pub async fn summaries(&self, key: &str, ids: &[String]) -> Result<Vec<Person>, WebError> {
        if !key_ok(key) {
            return Err(Self::no_key());
        }
        let mut out: Vec<Person> = Vec::new();
        let mut seen = HashSet::new();
        let list: Vec<&String> = ids.iter().filter(|id| id_ok(id) && seen.insert(id.as_str())).collect();
        for chunk in list.chunks(100) {
            let joined: Vec<&str> = chunk.iter().map(|s| s.as_str()).collect();
            let j = self
                .json(&format!("https://api.steampowered.com/ISteamUser/GetPlayerSummaries/v2/?key={}&steamids={}", key.trim(), joined.join(",")))
                .await?;
            let players = js::path(&j, &["response", "players"]).and_then(Value::as_array).cloned().unwrap_or_default();
            for p in &players {
                let id = js::text(p.get("steamid"));
                if !id_ok(&id) {
                    continue;
                }
                let mut avatar = js::text(p.get("avatarfull"));
                if avatar.is_empty() {
                    avatar = js::text(p.get("avatarmedium"));
                }
                if avatar.is_empty() {
                    avatar = js::text(p.get("avatar"));
                }
                let game_id = js::text(p.get("gameid"));
                let person = Person {
                    id: id.clone(),
                    name: js::text(p.get("personaname")),
                    avatar,
                    state: js::num_or0(p.get("personastate")) as i64,
                    game_id: if js::is_digits(&game_id, 1, 20) { game_id } else { String::new() },
                    game_name: js::text(p.get("gameextrainfo")),
                    visible: js::number(p.get("communityvisibilitystate")) == 3.0,
                };
                if let Some(slot) = out.iter_mut().find(|x| x.id == id) {
                    *slot = person;
                } else {
                    out.push(person);
                }
            }
        }
        Ok(out)
    }

    /// App ids the account owns (needs the key's own account, or a public game list).
    pub async fn owned_apps(&self, key: &str, steam_id: &str) -> Result<HashSet<String>, WebError> {
        if !key_ok(key) {
            return Ok(HashSet::new());
        }
        let j = self
            .json(&format!(
                "https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/?key={}&steamid={steam_id}&include_played_free_games=1&include_free_sub=1&skip_unvetted_apps=0",
                key.trim()
            ))
            .await?;
        let games = js::path(&j, &["response", "games"]).and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(games.iter().map(|g| js::text(g.get("appid"))).collect())
    }

    /// The store price of an app for a country ("" = Steam picks from the connection).
    /// None when there is no price to show.
    pub async fn price(&self, app_id: &str, country: &str) -> Result<Option<Price>, WebError> {
        let cc = if country.len() == 2 && country.bytes().all(|b| b.is_ascii_alphabetic()) { format!("&cc={}", country.to_uppercase()) } else { String::new() };
        let id = js::num_text(js::str_number(app_id));
        let j = self.json(&format!("https://store.steampowered.com/api/appdetails?appids={id}&filters=price_overview{cc}")).await?;
        let e = j.get(&id);
        if !e.is_some_and(|e| js::truthy(e.get("success"))) {
            return Ok(None);
        }
        let po = e.and_then(|e| e.get("data")).and_then(|d| d.get("price_overview"));
        if let Some(po) = po.filter(|po| js::truthy(po.get("final_formatted"))) {
            let discount = js::num_or0(po.get("discount_percent"));
            let initial = js::text(po.get("initial_formatted"));
            return Ok(Some(Price {
                text: js::text(po.get("final_formatted")).trim().to_string(),
                free: false,
                discount,
                normal: if discount > 0.0 && !initial.is_empty() { initial.trim().to_string() } else { String::new() },
            }));
        }
        // No price: free, or not for sale. Ask once more for the "is it free" flag.
        let b = self.json(&format!("https://store.steampowered.com/api/appdetails?appids={id}&filters=basic{cc}")).await?;
        let be = b.get(&id);
        let free = be.is_some_and(|be| js::truthy(be.get("success")) && js::truthy(be.get("data").and_then(|d| d.get("is_free"))));
        Ok(free.then(|| Price { text: "Free".into(), free: true, discount: 0.0, normal: String::new() }))
    }

    /// The currency the store uses for this connection when no country is chosen (it goes by
    /// where the connection seems to come from). Looked up from a paid game's price, every 6 hours.
    pub async fn store_currency(&self) -> Result<Option<String>, WebError> {
        if let Some((at, code)) = self.currency.borrow().as_ref() {
            if (self.now)() - at < 6.0 * 3600.0 * 1000.0 {
                return Ok(code.clone());
            }
        }
        let j = self.json("https://store.steampowered.com/api/appdetails?appids=620&filters=price_overview").await?;
        let cur = js::text(js::path(&j, &["620", "data", "price_overview", "currency"]));
        let code = (cur.len() == 3 && cur.bytes().all(|b| b.is_ascii_uppercase())).then_some(cur);
        *self.currency.borrow_mut() = Some(((self.now)(), code.clone()));
        Ok(code)
    }

    /// Downloads a friend's avatar.
    pub async fn avatar(&self, url: &str) -> Option<Art> {
        let r = self.get(url, 10000).await.ok()?;
        if r.status != 200 || r.body.is_empty() {
            return None;
        }
        let ty = r.header("content-type").unwrap_or("").split(';').next().unwrap_or("").to_string();
        Some(Art { mime: if ty.is_empty() { "image/jpeg".into() } else { ty }, data: r.body })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::http::fake::{FakeHttp, ok};
    use serde_json::json;
    use std::cell::Cell;

    pub const KEY: &str = "0123456789ABCDEF0123456789ABCDEF";

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    fn clocked(http: Rc<FakeHttp>) -> (SteamWeb, Rc<Cell<f64>>) {
        let c = Rc::new(Cell::new(1e12));
        let c2 = c.clone();
        (SteamWeb::with_clock(http, Box::new(move || c2.get())), c)
    }

    #[test]
    fn summaries_friends_and_owned_games_are_parsed() {
        let http = Rc::new(FakeHttp::default());
        let table: Vec<(&str, u16, Value)> = vec![
            ("https://api.steampowered.com/ISteamUser/GetFriendList", 200, json!({ "friendslist": { "friends": [{ "steamid": "76561198000000001" }, { "steamid": "nope" }] } })),
            ("https://api.steampowered.com/ISteamUser/GetPlayerSummaries", 200, json!({ "response": { "players": [
                { "steamid": "76561198000000001", "personaname": "Alice", "avatarfull": "https://avatars.steamstatic.com/a_full.jpg", "personastate": 1, "gameid": "730", "gameextrainfo": "Counter-Strike 2", "communityvisibilitystate": 3 }
            ] } })),
            ("https://api.steampowered.com/IPlayerService/GetOwnedGames", 200, json!({ "response": { "games": [{ "appid": 10 }, { "appid": 20 }] } })),
            ("https://store.steampowered.com/api/appdetails?appids=600&filters=price_overview", 200, json!({ "600": { "success": true, "data": { "price_overview": { "final_formatted": "$9.99" } } } })),
            ("https://store.steampowered.com/api/appdetails?appids=700&filters=price_overview", 200, json!({ "700": { "success": true, "data": [] } })),
            ("https://store.steampowered.com/api/appdetails?appids=700&filters=basic", 200, json!({ "700": { "success": true, "data": { "is_free": true } } })),
        ];
        for (prefix, status, body) in table {
            http.on(move |u, _| u.starts_with(prefix).then(|| ok(status, body.to_string())));
        }
        let web = SteamWeb::new(http.clone());
        let r = rt();
        assert_eq!(r.block_on(web.friend_ids(KEY, "76561198000000009")).unwrap(), vec!["76561198000000001"]);
        let s = r.block_on(web.summaries(KEY, &["76561198000000001".into(), "junk".into()])).unwrap();
        assert_eq!(
            s[0],
            Person {
                id: "76561198000000001".into(),
                name: "Alice".into(),
                avatar: "https://avatars.steamstatic.com/a_full.jpg".into(),
                state: 1,
                game_id: "730".into(),
                game_name: "Counter-Strike 2".into(),
                visible: true
            }
        );
        let owned = r.block_on(web.owned_apps(KEY, "76561198000000009")).unwrap();
        assert_eq!(owned, HashSet::from(["10".to_string(), "20".to_string()]));
        assert_eq!(r.block_on(web.price("600", "us")).unwrap().unwrap(), Price { text: "$9.99".into(), free: false, discount: 0.0, normal: "".into() });
        assert_eq!(r.block_on(web.price("700", "")).unwrap().unwrap().text, "Free");
        assert!(http.urls().iter().all(|u| u.starts_with("https://api.steampowered.com/") || u.starts_with("https://store.steampowered.com/")));
        assert!(http.urls().iter().any(|u| u.contains("cc=US")));
        assert_eq!(r.block_on(web.get("https://evil.example.com/x", 1000)).unwrap_err().message, "host not allowed");
        assert_eq!(r.block_on(web.summaries("short", &[])).unwrap_err().code, "no_key");
        assert!(key_ok(KEY));
    }

    #[test]
    fn a_rejected_key_is_reported_as_bad_key() {
        let http = Rc::new(FakeHttp::default());
        http.on(|u, _| u.starts_with("https://api.steampowered.com/").then(|| ok(403, "Forbidden")));
        let web = SteamWeb::new(http);
        assert_eq!(rt().block_on(web.summaries(KEY, &["76561198000000001".into()])).unwrap_err().code, "bad_key");
    }

    #[test]
    fn sale_prices_come_back_with_the_normal_price() {
        let http = Rc::new(FakeHttp::default());
        http.on(|u, _| {
            Some(ok(
                200,
                if u.contains("appids=10&") {
                    json!({ "10": { "success": true, "data": { "price_overview": { "currency": "USD", "discount_percent": 75, "initial_formatted": "$19.99", "final_formatted": "$4.99" } } } })
                } else {
                    json!({ "20": { "success": true, "data": { "price_overview": { "currency": "USD", "discount_percent": 0, "initial_formatted": "", "final_formatted": "$9.99" } } } })
                }
                .to_string(),
            ))
        });
        let (web, c) = clocked(http.clone());
        let r = rt();
        assert_eq!(r.block_on(web.price("10", "")).unwrap().unwrap(), Price { text: "$4.99".into(), free: false, discount: 75.0, normal: "$19.99".into() });
        c.set(c.get() + 5000.0);
        assert_eq!(r.block_on(web.price("20", "gb")).unwrap().unwrap(), Price { text: "$9.99".into(), free: false, discount: 0.0, normal: "".into() });
        assert!(http.urls()[1].contains("&cc=GB"));
    }

    #[test]
    fn web_api_calls_are_capped_and_pause_after_slow_down() {
        let http = Rc::new(FakeHttp::default());
        let status = Rc::new(Cell::new(200u16));
        let s2 = status.clone();
        http.on(move |_, _| Some(ok(s2.get(), json!({ "friendslist": { "friends": [] } }).to_string())));
        let (web, c) = clocked(http.clone());
        let r = rt();
        let me = "76561198000000000";
        for _ in 0..30 {
            r.block_on(web.friend_ids(KEY, me)).unwrap();
        }
        assert_eq!(r.block_on(web.friend_ids(KEY, me)).unwrap_err().code, "rate");
        assert_eq!(http.calls.borrow().len(), 30, "the 31st call in a minute never reaches Steam");
        c.set(c.get() + 61000.0);
        status.set(429);
        assert_eq!(r.block_on(web.friend_ids(KEY, me)).unwrap_err().code, "rate");
        status.set(200);
        c.set(c.get() + 60000.0); // still inside the 2-minute pause
        assert_eq!(r.block_on(web.friend_ids(KEY, me)).unwrap_err().code, "rate");
        assert_eq!(http.calls.borrow().len(), 31);
        c.set(c.get() + 61000.0);
        r.block_on(web.friend_ids(KEY, me)).unwrap();
        assert_eq!(http.calls.borrow().len(), 32);
    }

    #[test]
    fn store_lookups_are_capped_and_a_refusal_pauses_them() {
        let http = Rc::new(FakeHttp::default());
        let status = Rc::new(Cell::new(200u16));
        let s2 = status.clone();
        http.on(move |_, _| Some(ok(s2.get(), json!({ "620": { "success": true, "data": { "price_overview": { "currency": "EUR", "final_formatted": "9,75€" } } } }).to_string())));
        let (web, c) = clocked(http.clone());
        let r = rt();
        for _ in 0..30 {
            r.block_on(web.price("620", "")).unwrap();
            c.set(c.get() + 2000.0);
        }
        assert_eq!(r.block_on(web.price("620", "")).unwrap_err().code, "rate");
        assert_eq!(http.calls.borrow().len(), 30);
        c.set(c.get() + 5.0 * 60000.0);
        status.set(403);
        assert_eq!(r.block_on(web.price("620", "")).unwrap_err().code, "rate");
        status.set(200);
        c.set(c.get() + 5.0 * 60000.0);
        assert_eq!(r.block_on(web.price("620", "")).unwrap_err().code, "rate", "still cooling off");
        c.set(c.get() + 6.0 * 60000.0);
        assert_eq!(r.block_on(web.store_currency()).unwrap().as_deref(), Some("EUR"));
        c.set(c.get() + 2000.0);
        assert_eq!(r.block_on(web.store_currency()).unwrap().as_deref(), Some("EUR"));
        assert_eq!(http.calls.borrow().len(), 32, "the detected currency is cached");
    }
}
