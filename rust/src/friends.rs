//! Follows what chosen Steam friends are doing, for the Launch Friends action.
//!
//! Steam's servers are asked (with the person's own Web API key, steamweb.rs) every 30 seconds
//! while a Launch Friends key is on screen, only about the friends those keys follow. Steam
//! doesn't say when a friend started a game, so "started" means "first seen playing it".

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use futures_util::future::LocalBoxFuture;

use crate::steamweb::{Person, SteamWeb, WebError};

const FRIENDS_TTL: f64 = 10.0 * 60.0 * 1000.0;
const OWNED_TTL: f64 = 30.0 * 60.0 * 1000.0;
const OWNED_RETRY: f64 = 60.0 * 1000.0; // after Steam couldn't be asked

/// A friend as last seen, with when they started their game and came online.
#[derive(Debug, Clone, PartialEq)]
pub struct Tracked {
    pub p: Person,
    pub game_since: f64,
    pub online_since: f64,
}

pub type SteamIdFn = Box<dyn Fn() -> LocalBoxFuture<'static, Option<String>>>;

pub struct FriendsTracker {
    pub web: Rc<SteamWeb>,
    api_key: Box<dyn Fn() -> String>,
    steam_id: SteamIdFn,
    now: Box<dyn Fn() -> f64>,
    pub on_change: RefCell<Option<Rc<dyn Fn()>>>,
    pub watching: RefCell<HashSet<String>>,
    pub people: RefCell<HashMap<String, Tracked>>,
    pub friends_cache: RefCell<Option<(f64, Vec<String>)>>,
    pub owned_cache: RefCell<Option<(f64, Rc<HashSet<String>>)>>,
    /// The last failed poll.
    pub error: RefCell<Option<WebError>>,
    pub timer: RefCell<Option<tokio::task::JoinHandle<()>>>,
    busy: Cell<bool>,
}

impl FriendsTracker {
    pub fn new(web: Rc<SteamWeb>, api_key: Box<dyn Fn() -> String>, steam_id: SteamIdFn, now: Box<dyn Fn() -> f64>) -> Rc<Self> {
        Rc::new(FriendsTracker {
            web,
            api_key,
            steam_id,
            now,
            on_change: RefCell::new(None),
            watching: RefCell::new(HashSet::new()),
            people: RefCell::new(HashMap::new()),
            friends_cache: RefCell::new(None),
            owned_cache: RefCell::new(None),
            error: RefCell::new(None),
            timer: RefCell::new(None),
            busy: Cell::new(false),
        })
    }

    pub fn changed(&self) {
        let cb = self.on_change.borrow().clone();
        if let Some(cb) = cb {
            cb();
        }
    }

    /// The friends any Launch Friends key follows.
    pub fn watch(self: &Rc<Self>, ids: HashSet<String>) {
        let added = ids.iter().any(|id| !self.watching.borrow().contains(id));
        *self.watching.borrow_mut() = ids;
        if added && self.timer.borrow().is_some() {
            self.poll_soon();
        }
    }

    pub fn start(self: &Rc<Self>, ms: u64) {
        if self.timer.borrow().is_some() {
            return;
        }
        let me = Rc::downgrade(self);
        let handle = tokio::task::spawn_local(async move {
            let mut iv = tokio::time::interval(std::time::Duration::from_millis(ms.max(1)));
            loop {
                iv.tick().await; // the first tick is straight away
                let Some(me) = me.upgrade() else { return };
                me.poll().await;
            }
        });
        *self.timer.borrow_mut() = Some(handle);
    }

    pub fn stop(&self) {
        if let Some(h) = self.timer.borrow_mut().take() {
            h.abort();
        }
    }

    pub fn poll_soon(self: &Rc<Self>) {
        let me = self.clone();
        tokio::task::spawn_local(async move {
            me.poll().await;
        });
    }

    /// Updates what the watched friends are doing. True if anything changed.
    pub async fn poll(&self) -> bool {
        if self.busy.replace(true) {
            return false;
        }
        // Cleared however this ends: `stop` can cut a poll short, and a poll that stayed "busy"
        // would block every later one.
        struct Done<'a>(&'a Cell<bool>);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let _done = Done(&self.busy);
        self.do_poll().await
    }

    async fn do_poll(&self) -> bool {
        let ids: Vec<String> = self.watching.borrow().iter().cloned().collect();
        if ids.is_empty() {
            return false;
        }
        let got = match self.web.summaries(&(self.api_key)(), &ids).await {
            Ok(g) => {
                *self.error.borrow_mut() = None;
                g
            }
            Err(e) => {
                *self.error.borrow_mut() = Some(e);
                return false;
            }
        };
        let changed = self.merge(got);
        if changed {
            self.changed();
        }
        changed
    }

    fn merge(&self, got: Vec<Person>) -> bool {
        let t = (self.now)();
        let mut changed = false;
        let mut people = self.people.borrow_mut();
        let playing_of = |p: &Person| if !p.game_id.is_empty() || !p.game_name.is_empty() { format!("{}|{}", p.game_id, p.game_name) } else { String::new() };
        for p in got {
            let old = people.get(&p.id);
            let playing = playing_of(&p);
            let before = old.map(|o| playing_of(&o.p));
            let game_since = if !playing.is_empty() && Some(&playing) == before.as_ref() {
                old.map(|o| o.game_since).unwrap_or(0.0)
            } else if !playing.is_empty() {
                t
            } else {
                0.0
            };
            let online_since = if p.state > 0 { old.filter(|o| o.p.state > 0).map(|o| o.online_since).unwrap_or(t) } else { 0.0 };
            match old {
                None => changed = true,
                Some(o) => {
                    if before.as_ref() != Some(&playing) || o.p.state != p.state || o.p.name != p.name || o.p.avatar != p.avatar {
                        changed = true;
                    }
                }
            }
            people.insert(p.id.clone(), Tracked { p, game_since, online_since });
        }
        changed
    }

    /// All friends with their status, for the inspector's picker.
    pub async fn friend_list(&self, force: bool) -> Result<Vec<Tracked>, WebError> {
        let key = (self.api_key)();
        let Some(me) = (self.steam_id)().await else {
            return Err(WebError { code: "no_user".into(), message: "Your Steam account wasn\u{2019}t found on this computer.".into() });
        };
        // A forced refresh (the panel's Refresh) still reuses a list fetched in the last 30 seconds.
        let age = self.friends_cache.borrow().as_ref().map(|(at, _)| (self.now)() - at).unwrap_or(f64::INFINITY);
        if age > FRIENDS_TTL || (force && age > 30000.0) {
            let ids = self.web.friend_ids(&key, &me).await?;
            *self.friends_cache.borrow_mut() = Some(((self.now)(), ids));
        }
        let ids = self.friends_cache.borrow().as_ref().map(|(_, ids)| ids.clone()).unwrap_or_default();
        let got = self.web.summaries(&key, &ids).await?;
        if self.merge(got) {
            self.changed();
        }
        let people = self.people.borrow();
        Ok(ids.iter().filter_map(|id| people.get(id).cloned()).collect())
    }

    /// App ids the person owns according to Steam (empty if Steam won't say). Asked again every
    /// 30 minutes; when that fails, the last answer is kept and Steam is asked again a minute later.
    pub async fn owned(&self) -> Rc<HashSet<String>> {
        let known = self.owned_cache.borrow().clone();
        if let Some((at, set)) = &known {
            if (self.now)() - at < OWNED_TTL {
                return set.clone();
            }
        }
        let asked = match (self.steam_id)().await {
            Some(me) => self.web.owned_apps(&(self.api_key)(), &me).await.ok(),
            None => None,
        };
        let now = (self.now)();
        let (at, set) = match asked {
            Some(set) => (now, Rc::new(set)),
            None => (now - OWNED_TTL + OWNED_RETRY, known.map(|(_, set)| set).unwrap_or_default()),
        };
        *self.owned_cache.borrow_mut() = Some((at, set.clone()));
        set
    }
}

/// Status order for "who to show when nobody is playing": online, then away, then busy.
pub fn status_rank(state: i64) -> i64 {
    match state {
        1 | 5 | 6 => 0,
        3 | 4 => 1,
        2 => 2,
        _ => 9,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::fake::{FakeHttp, ok};
    use crate::steamweb::tests::KEY;
    use futures_util::FutureExt;
    use serde_json::json;

    #[test]
    fn the_tracker_notes_when_a_game_was_first_seen_and_when_someone_came_online() {
        let http = Rc::new(FakeHttp::default());
        let game = Rc::new(RefCell::new(String::new()));
        let g2 = game.clone();
        http.on(move |_, _| {
            Some(ok(200, json!({ "response": { "players": [{ "steamid": "76561198000000001", "personaname": "A", "personastate": 1, "gameid": *g2.borrow(), "communityvisibilitystate": 3 }] } }).to_string()))
        });
        let clock = Rc::new(Cell::new(1000.0));
        let c2 = clock.clone();
        let web = Rc::new(SteamWeb::new(http));
        let t = FriendsTracker::new(web, Box::new(|| KEY.to_string()), Box::new(|| async { Some("1".to_string()) }.boxed_local()), Box::new(move || c2.get()));
        let changes = Rc::new(Cell::new(0));
        let ch = changes.clone();
        *t.on_change.borrow_mut() = Some(Rc::new(move || ch.set(ch.get() + 1)));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let local = tokio::task::LocalSet::new();
        local.block_on(&rt, async {
            t.watch(HashSet::from(["76561198000000001".to_string()]));
            assert!(t.poll().await);
            let id = "76561198000000001";
            assert_eq!(t.people.borrow()[id].online_since, 1000.0);
            clock.set(2000.0);
            assert!(!t.poll().await); // nothing new
            *game.borrow_mut() = "730".into();
            clock.set(3000.0);
            t.poll().await;
            assert_eq!(t.people.borrow()[id].game_since, 3000.0);
            clock.set(4000.0);
            t.poll().await;
            assert_eq!(t.people.borrow()[id].game_since, 3000.0); // still the same game
            assert_eq!(t.people.borrow()[id].online_since, 1000.0);
            assert_eq!(changes.get(), 2);
        });
        assert_eq!([1, 3, 2, 0].map(status_rank), [0, 1, 2, 9]);
    }

    fn tracker(http: Rc<FakeHttp>, clock: Rc<Cell<f64>>) -> Rc<FriendsTracker> {
        FriendsTracker::new(
            Rc::new(SteamWeb::new(http)),
            Box::new(|| KEY.to_string()),
            Box::new(|| async { Some("1".to_string()) }.boxed_local()),
            Box::new(move || clock.get()),
        )
    }

    #[test]
    fn a_poll_cut_short_by_leaving_the_page_does_not_block_later_ones() {
        let http = Rc::new(FakeHttp { delay_ms: 300, ..Default::default() });
        http.on(|_, _| Some(ok(200, json!({ "response": { "players": [{ "steamid": "76561198000000001", "personaname": "A", "personastate": 1 }] } }).to_string())));
        let t = tracker(http.clone(), Rc::new(Cell::new(1000.0)));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&rt, async {
            t.watch(HashSet::from(["76561198000000001".to_string()]));
            t.start(60_000);
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            assert_eq!(http.calls.borrow().len(), 1, "the first poll is waiting for Steam");
            t.stop();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            assert!(t.poll().await, "the key came back: friends are checked again");
        });
    }

    #[test]
    fn owned_games_survive_a_failed_request() {
        let http = Rc::new(FakeHttp::default());
        let status = Rc::new(Cell::new(500u16));
        let s2 = status.clone();
        http.on(move |_, _| Some(ok(s2.get(), json!({ "response": { "games": [{ "appid": 10 }] } }).to_string())));
        let clock = Rc::new(Cell::new(1e9));
        let t = tracker(http.clone(), clock.clone());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            assert!(t.owned().await.is_empty());
            status.set(200);
            assert!(t.owned().await.is_empty(), "not asked again straight away");
            clock.set(clock.get() + 61_000.0);
            assert!(t.owned().await.contains("10"), "asked again a minute later");
            clock.set(clock.get() + OWNED_TTL);
            status.set(500);
            assert!(t.owned().await.contains("10"), "a failure doesn't forget the games");
            assert_eq!(http.calls.borrow().len(), 3);
        });
    }
}
