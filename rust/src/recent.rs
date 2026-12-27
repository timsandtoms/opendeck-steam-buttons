//! Keeps the list of recently played titles (most recent first) for the Launch Recent action:
//! the same idea as the "recent games" list in Steam's tray menu.
//!
//! Play times come from Steam's own files (steam.rs read_last_played). Steam doesn't always save
//! them the moment a game starts, so two more hints are layered on top:
//!   - the game Steam reports as running right now counts as played now;
//!   - a title launched from one of this plugin's buttons counts as played now.
//!
//! While any Launch Recent key is on screen the files are checked every few seconds (only their
//! modification times, unless something changed).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use futures_util::future::LocalBoxFuture;

use crate::steam::{Game, ScanCtx, last_played_signature, read_last_played, running_app_id};

const RESCAN_GAP_MS: f64 = 60.0 * 1000.0; // at most one library rescan a minute for titles we don't know

/// The library as the tracker needs it.
#[derive(Clone)]
pub struct LibSnap {
    pub games: Rc<Vec<Game>>,
    pub ctx: Rc<ScanCtx>,
    pub scanned_at: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecentEntry {
    pub key: String,
    pub name: String,
    pub t: f64,
    pub game: Game,
}

pub type LoadFn = Box<dyn Fn(bool) -> LocalBoxFuture<'static, Option<LibSnap>>>;

pub struct RecentTracker {
    load: LoadFn,
    pub on_change: RefCell<Option<Rc<dyn Fn()>>>,
    now: Box<dyn Fn() -> f64>,
    max: usize,
    pub list: RefCell<Vec<RecentEntry>>,
    sig: RefCell<String>,
    /// key -> seconds, launched from our buttons (in the order they were first launched).
    launched: RefCell<Vec<(String, f64)>>,
    running: Cell<(u32, f64)>,
    last_rescan: Cell<f64>,
    pub timer: RefCell<Option<tokio::task::JoinHandle<()>>>,
    lock: tokio::sync::Mutex<()>,
    /// Stands in for Steam's "running app" (tests).
    running_override: RefCell<Option<Box<dyn Fn() -> u32>>>,
}

impl RecentTracker {
    pub fn new(load: LoadFn, max: usize, now: Box<dyn Fn() -> f64>) -> Rc<Self> {
        Rc::new(RecentTracker {
            load,
            on_change: RefCell::new(None),
            now,
            max,
            list: RefCell::new(Vec::new()),
            sig: RefCell::new(String::new()),
            launched: RefCell::new(Vec::new()),
            running: Cell::new((0, 0.0)),
            last_rescan: Cell::new(0.0),
            timer: RefCell::new(None),
            lock: tokio::sync::Mutex::new(()),
            running_override: RefCell::new(None),
        })
    }

    pub fn start(self: &Rc<Self>, interval_ms: u64) {
        if self.timer.borrow().is_some() {
            return;
        }
        let me = Rc::downgrade(self);
        let first = self.clone();
        tokio::task::spawn_local(async move {
            first.refresh(true).await;
        });
        let handle = tokio::task::spawn_local(async move {
            let mut iv = tokio::time::interval(std::time::Duration::from_millis(interval_ms.max(1)));
            iv.tick().await; // the first tick is straight away
            loop {
                iv.tick().await;
                let Some(me) = me.upgrade() else { return };
                me.refresh(false).await;
            }
        });
        *self.timer.borrow_mut() = Some(handle);
    }

    pub fn stop(&self) {
        if let Some(h) = self.timer.borrow_mut().take() {
            h.abort();
        }
    }

    pub fn running_now(&self) -> bool {
        self.timer.borrow().is_some()
    }

    /// A title was just launched from one of our buttons: the next `refresh` counts it as played now.
    pub fn note_launch(&self, key: &str) {
        // A game added by its AppID ("c220") has the same play times as one from the library ("s220").
        let key = key.strip_prefix('c').map_or(key.to_string(), |id| format!("s{id}"));
        let t = ((self.now)() / 1000.0).floor();
        let mut l = self.launched.borrow_mut();
        if let Some(slot) = l.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = t;
        } else {
            l.push((key, t));
        }
    }

    /// Re-reads play times if anything changed (or always, with force). True if the list changed.
    pub async fn refresh(&self, force: bool) -> bool {
        if let Ok(_g) = self.lock.try_lock() {
            return self.do_refresh(force).await;
        }
        let _g = self.lock.lock().await;
        if force { self.do_refresh(true).await } else { false }
    }

    async fn do_refresh(&self, force: bool) -> bool {
        let Some(mut lib) = (self.load)(false).await else { return self.set(vec![]) };
        let now_sec = ((self.now)() / 1000.0).floor();

        let running = match self.running_override.borrow().as_ref() {
            Some(f) => f(),
            None => running_app_id(&lib.ctx.root),
        };
        if running != self.running.get().0 {
            self.running.set((running, if running != 0 { now_sec } else { 0.0 }));
        }

        let launched: Vec<(String, f64)> = self.launched.borrow().clone();
        let sig = format!(
            "{}|{}|{}",
            last_played_signature(&lib.ctx),
            self.running.get().0,
            launched.iter().map(|(_, t)| crate::js::num_text(*t)).collect::<Vec<_>>().join(",")
        );
        if !force && *self.sig.borrow() == sig {
            return false;
        }
        *self.sig.borrow_mut() = sig;

        let mut times = read_last_played(&lib.ctx);
        let mut bump = |key: &str, t: f64| {
            if t > *times.get(key).unwrap_or(&0.0) {
                times.insert(key.to_string(), t);
            }
        };
        for (key, t) in &launched {
            bump(key, *t);
        }
        let (rid, since) = self.running.get();
        if rid != 0 {
            bump(&format!("s{rid}"), since);
        }

        let mut by_key: HashMap<&str, &Game> = lib.games.iter().map(|g| (g.key.as_str(), g)).collect();
        // A title played after the last library scan that the scan doesn't know: probably just
        // installed. Scan again (not too often), so it can be named and shown.
        let unknown_new = times.iter().any(|(key, t)| !by_key.contains_key(key.as_str()) && t * 1000.0 > lib.scanned_at);
        let again = if unknown_new && (self.now)() - self.last_rescan.get() > RESCAN_GAP_MS {
            self.last_rescan.set((self.now)());
            drop(by_key);
            let again = (self.load)(true).await;
            if let Some(a) = again {
                lib = a;
            }
            by_key = lib.games.iter().map(|g| (g.key.as_str(), g)).collect();
            true
        } else {
            false
        };
        let _ = again;

        let mut list: Vec<(String, f64, Game)> = times
            .iter()
            .filter_map(|(key, t)| by_key.get(key.as_str()).filter(|g| g.installed).map(|g| (key.clone(), *t, (*g).clone())))
            .collect();
        // Newest first; ties keep a stable order by key so the list doesn't jump about.
        list.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));
        list.truncate(self.max);
        let list = list.into_iter().map(|(key, t, game)| RecentEntry { key, name: game.name.clone(), t, game }).collect();
        self.set(list)
    }

    fn set(&self, list: Vec<RecentEntry>) -> bool {
        let same = {
            let cur = self.list.borrow();
            list.len() == cur.len() && list.iter().zip(cur.iter()).all(|(a, b)| a.key == b.key && a.name == b.name)
        };
        *self.list.borrow_mut() = list;
        if !same {
            let cb = self.on_change.borrow().clone();
            if let Some(cb) = cb {
                cb();
            }
        }
        !same
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;

    fn acf(dir: &std::path::Path, id: u32, name: &str, last: u64) {
        std::fs::write(
            dir.join("steamapps").join(format!("appmanifest_{id}.acf")),
            format!("\"AppState\" {{ \"appid\" \"{id}\" \"name\" \"{name}\" \"StateFlags\" \"4\" \"LastPlayed\" \"{last}\" }}"),
        )
        .unwrap();
    }

    #[test]
    fn lists_installed_titles_newest_first_and_follows_changes() {
        let root = crate::steam::tests::temp_tree(&[("steamapps/libraryfolders.vdf", b"\"libraryfolders\" {}")]);
        std::fs::create_dir_all(root.join("userdata/1/config")).unwrap();
        acf(&root, 10, "Ten", 100);
        acf(&root, 20, "Twenty", 300);
        acf(&root, 30, "Thirty", 200);
        let path = root.to_str().unwrap().to_string();
        let scans = Rc::new(Cell::new(0));
        let s2 = scans.clone();
        let p2 = path.clone();
        let load: LoadFn = Box::new(move |_force| {
            s2.set(s2.get() + 1);
            let r = crate::steam::scan_library(&p2);
            async move { Some(LibSnap { games: Rc::new(r.games), ctx: Rc::new(r.ctx.unwrap()), scanned_at: crate::js::now_ms() }) }.boxed_local()
        });
        let clock = Rc::new(Cell::new(1_000_000_000.0));
        let c2 = clock.clone();
        let t = RecentTracker::new(load, 2, Box::new(move || c2.get()));
        *t.running_override.borrow_mut() = Some(Box::new(|| 0));
        let changes = Rc::new(Cell::new(0));
        let ch = changes.clone();
        *t.on_change.borrow_mut() = Some(Rc::new(move || ch.set(ch.get() + 1)));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            assert!(t.refresh(true).await);
            let keys = |t: &RecentTracker| t.list.borrow().iter().map(|e| e.key.clone()).collect::<Vec<_>>();
            assert_eq!(keys(&t), ["s20", "s30"]);
            assert!(!t.refresh(false).await); // nothing changed
            // Launched from a button: counts as played now.
            t.note_launch("c10");
            assert!(t.refresh(false).await);
            assert_eq!(keys(&t), ["s10", "s20"]);
            // Steam says a game is running.
            *t.running_override.borrow_mut() = Some(Box::new(|| 30));
            clock.set(clock.get() + 5000.0);
            t.refresh(false).await;
            assert_eq!(keys(&t), ["s30", "s10"]);
            assert_eq!(changes.get(), 3);
        });
        std::fs::remove_dir_all(root).ok();
    }
}
