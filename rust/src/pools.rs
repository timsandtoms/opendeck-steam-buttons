//! Game pools for the Pool Knob and Pool Display actions.
//!
//! A pool is a named list of games ("Multiplayer", "Singleplayer", ...). Pools live in the
//! plugin's global settings, so they exist on their own: removing a key doesn't remove its pool.
//! Each pool has a current pick that knobs move (in order or at random) and displays show; the
//! picks are kept in a small file so they survive restarts.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::js;

const MAX_POOLS: usize = 100;
pub const MAX_ITEMS: usize = 500;
const HISTORY: usize = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct PoolItem {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pool {
    pub id: String,
    pub name: String,
    pub items: Vec<PoolItem>,
    /// "manual", "name" or "recent".
    pub sort: String,
}

fn game_key_ok(k: &str) -> bool {
    let mut c = k.chars();
    matches!(c.next(), Some('s' | 'c' | 'n')) && js::is_digits(&k[1..], 1, 10)
}

/// The pools from global settings, cleaned up.
pub fn read_pools(global: &Value) -> Vec<Pool> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let list = global.get("pools").and_then(Value::as_array).cloned().unwrap_or_default();
    for p in list.iter().take(MAX_POOLS) {
        let Some(id) = p.get("id").and_then(Value::as_str) else { continue };
        if !(1..=24).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_alphanumeric()) || seen.contains(id) {
            continue;
        }
        seen.insert(id.to_string());
        let mut keys = HashSet::new();
        let items: Vec<PoolItem> = p
            .get("items")
            .and_then(Value::as_array)
            .map(|a| a.as_slice())
            .unwrap_or(&[])
            .iter()
            .filter(|g| {
                let k = js::text(g.get("key"));
                let ok = js::truthy(Some(g)) && game_key_ok(&k) && !keys.contains(&k);
                if ok {
                    keys.insert(k);
                }
                ok
            })
            .take(MAX_ITEMS)
            .map(|g| {
                let key = js::text(g.get("key"));
                let id = js::text(g.get("id"));
                PoolItem {
                    kind: if g.get("kind").and_then(Value::as_str) == Some("nonsteam") { "nonsteam".into() } else { "steam".into() },
                    id: if id.is_empty() { key[1..].to_string() } else { id },
                    name: js::text(g.get("name")),
                    key,
                }
            })
            .collect();
        let name = js::text(p.get("name"));
        let name = if name.is_empty() { "Pool".to_string() } else { name };
        let sort = p.get("sort").and_then(Value::as_str).filter(|s| *s == "name" || *s == "recent").unwrap_or("manual");
        out.push(Pool { id: id.to_string(), name: name.chars().take(60).collect(), items, sort: sort.to_string() });
    }
    out
}

/// Compares names the way people expect: ignoring case and accents, numbers by value.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let fold = |s: &str| -> Vec<char> { s.nfkd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).flat_map(|c| c.to_lowercase()).collect() };
    let (a, b) = (fold(a), fold(b));
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let si = i;
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let na: String = a[si..i].iter().collect::<String>().trim_start_matches('0').to_string();
            let nb: String = b[sj..j].iter().collect::<String>().trim_start_matches('0').to_string();
            let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(&nb));
            if o != Ordering::Equal {
                return o;
            }
        } else {
            let o = a[i].cmp(&b[j]);
            if o != Ordering::Equal {
                return o;
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

#[derive(Debug, Clone, PartialEq)]
pub struct PickState {
    pub key: String,
    pub history: Vec<String>,
    pub pos: i64,
    pub changed_at: f64,
}

pub struct PoolPicks {
    file: Option<PathBuf>,
    random: Box<dyn Fn() -> f64>,
    now: Box<dyn Fn() -> f64>,
    pub picks: RefCell<HashMap<String, PickState>>,
    save_timer: RefCell<Option<tokio::task::JoinHandle<()>>>,
}

impl PoolPicks {
    pub fn new(file: Option<PathBuf>, random: Box<dyn Fn() -> f64>, now: Box<dyn Fn() -> f64>) -> Self {
        let p = PoolPicks { file, random, now, picks: RefCell::new(HashMap::new()), save_timer: RefCell::new(None) };
        p.load();
        p
    }

    fn load(&self) {
        let Some(file) = &self.file else { return };
        let Ok(bytes) = std::fs::read(file) else { return };
        let Ok(Value::Object(raw)) = serde_json::from_slice::<Value>(&bytes) else { return };
        let mut picks = self.picks.borrow_mut();
        for (id, v) in raw {
            let Some(key) = v.get("key").and_then(Value::as_str) else { continue };
            let all: Vec<String> = v.get("history").and_then(Value::as_array).map(|a| a.iter().filter_map(|k| k.as_str().map(String::from)).collect()).unwrap_or_default();
            let history: Vec<String> = all[all.len().saturating_sub(HISTORY)..].to_vec();
            let max_pos = history.len().saturating_sub(1) as i64;
            let pos = (js::num_or0(v.get("pos")) as i64).clamp(0, max_pos);
            picks.insert(id, PickState { key: key.to_string(), history, pos, changed_at: js::num_or0(v.get("changedAt")) });
        }
    }

    fn to_json(&self) -> String {
        let mut m = Map::new();
        for (id, st) in self.picks.borrow().iter() {
            m.insert(id.clone(), json!({ "key": st.key, "history": st.history, "pos": st.pos, "changedAt": st.changed_at }));
        }
        Value::Object(m).to_string()
    }

    /// Writes the picks file now.
    pub fn flush(&self) {
        let Some(file) = &self.file else { return };
        let _ = (|| -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = PathBuf::from(format!("{}.{}.tmp", file.display(), std::process::id()));
            std::fs::write(&tmp, self.to_json())?;
            std::fs::rename(&tmp, file)
        })();
    }

    /// Saves a second after the last change (picks still work this session if it fails).
    fn save(&self) {
        if self.file.is_none() {
            return;
        }
        if let Some(h) = self.save_timer.borrow_mut().take() {
            h.abort();
        }
        if tokio::runtime::Handle::try_current().is_err() {
            self.flush();
            return;
        }
        let json = self.to_json();
        let file = self.file.clone().unwrap();
        let h = tokio::task::spawn_local(async move {
            tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
            let _ = (|| -> std::io::Result<()> {
                if let Some(dir) = file.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                let tmp = PathBuf::from(format!("{}.{}.tmp", file.display(), std::process::id()));
                std::fs::write(&tmp, json)?;
                std::fs::rename(&tmp, &file)
            })();
        });
        *self.save_timer.borrow_mut() = Some(h);
    }

    /// The pool's games in the order the knob steps through them.
    pub fn ordered(&self, pool: &Pool, last_played: Option<&HashMap<String, f64>>) -> Vec<PoolItem> {
        let mut items = pool.items.clone();
        if pool.sort == "name" {
            items.sort_by(|a, b| natural_cmp(&a.name, &b.name));
        } else if pool.sort == "recent" {
            if let Some(lp) = last_played {
                let t = |k: &str| *lp.get(k).unwrap_or(&0.0);
                items.sort_by(|a, b| t(&b.key).partial_cmp(&t(&a.key)).unwrap_or(Ordering::Equal));
            }
        }
        items
    }

    /// The current pick of a pool (its first game if nothing was picked yet, or the pick left the pool).
    pub fn current(&self, pool: &Pool, last_played: Option<&HashMap<String, f64>>) -> Option<PoolItem> {
        let items = self.ordered(pool, last_played);
        let first = items.first()?.clone();
        let st = self.picks.borrow().get(&pool.id).cloned();
        if let Some(hit) = st.as_ref().and_then(|st| items.iter().find(|g| g.key == st.key)) {
            return Some(hit.clone());
        }
        // Nothing picked yet (or the pick left the pool): the first game becomes the pick, so that
        // reordering the pool later doesn't change what is shown.
        let changed_at = st.map(|s| s.changed_at).unwrap_or(0.0);
        self.picks.borrow_mut().insert(pool.id.clone(), PickState { key: first.key.clone(), history: vec![first.key.clone()], pos: 0, changed_at });
        self.save();
        Some(first)
    }

    pub fn changed_at(&self, pool_id: &str) -> f64 {
        self.picks.borrow().get(pool_id).map(|s| s.changed_at).unwrap_or(0.0)
    }

    fn set(&self, pool: &Pool, key: &str, keep_history: bool) {
        {
            let mut picks = self.picks.borrow_mut();
            let st = picks.entry(pool.id.clone()).or_insert_with(|| PickState { key: String::new(), history: vec![], pos: -1, changed_at: 0.0 });
            st.key = key.to_string();
            if !keep_history {
                st.history.truncate((st.pos + 1).max(0) as usize);
                st.history.push(key.to_string());
                if st.history.len() > HISTORY {
                    st.history.remove(0);
                }
                st.pos = st.history.len() as i64 - 1;
            }
            st.changed_at = (self.now)();
        }
        self.save();
    }

    fn random_other(&self, items: &[PoolItem], not_key: &str) -> Option<PoolItem> {
        if items.len() < 2 {
            return items.first().cloned();
        }
        let others: Vec<&PoolItem> = items.iter().filter(|g| g.key != not_key).collect();
        let i = ((self.random)() * others.len() as f64).floor() as usize;
        others.get(i).or(others.first()).map(|g| (*g).clone())
    }

    /// Turns the knob.
    ///   scroll  - step through the pool in order (wrapping round)
    ///   random  - turning right picks a new random game; turning left goes back through earlier picks
    ///   shuffle - every turn, either way, picks a new random game
    pub fn turn(&self, pool: &Pool, ticks: i64, mode: &str, last_played: Option<&HashMap<String, f64>>) -> Option<PoolItem> {
        let items = self.ordered(pool, last_played);
        if items.is_empty() || ticks == 0 {
            return self.current(pool, last_played);
        }
        let cur = self.current(pool, last_played)?;
        if !self.picks.borrow().contains_key(&pool.id) {
            self.picks.borrow_mut().insert(pool.id.clone(), PickState { key: cur.key.clone(), history: vec![cur.key.clone()], pos: 0, changed_at: 0.0 });
        }
        if mode == "scroll" {
            let i = items.iter().position(|g| g.key == cur.key).map(|i| i as i64).unwrap_or(-1);
            let n = items.len() as i64;
            let next = items[(((i + ticks) % n + n) % n) as usize].clone();
            self.set(pool, &next.key, false);
            return Some(next);
        }
        if mode == "shuffle" || ticks > 0 {
            let mut pick = cur;
            let steps = if mode == "shuffle" { 1 } else { ticks };
            for _ in 0..steps {
                // Turning right after going back: step forward through the earlier picks again first.
                if mode == "random" {
                    let again = {
                        let mut picks = self.picks.borrow_mut();
                        let st = picks.get_mut(&pool.id);
                        match st {
                            Some(st) if st.pos < st.history.len() as i64 - 1 => {
                                st.pos += 1;
                                let k = st.history[st.pos as usize].clone();
                                Some(items.iter().find(|g| g.key == k).cloned())
                            }
                            _ => None,
                        }
                    };
                    if let Some(Some(again)) = again {
                        self.set(pool, &again.key, true);
                        pick = again;
                        continue;
                    }
                }
                pick = self.random_other(&items, &pick.key)?;
                self.set(pool, &pick.key, false);
            }
            return Some(pick);
        }
        // random, turning left: back through earlier picks (a new random one once they run out)
        let mut pick = cur;
        for _ in 0..-ticks {
            let back = {
                let mut picks = self.picks.borrow_mut();
                match picks.get_mut(&pool.id) {
                    Some(st) if st.pos > 0 => {
                        st.pos -= 1;
                        let k = st.history[st.pos as usize].clone();
                        Some(items.iter().find(|g| g.key == k).cloned())
                    }
                    _ => None,
                }
            };
            if let Some(Some(back)) = back {
                self.set(pool, &back.key, true);
                pick = back;
                continue;
            }
            pick = self.random_other(&items, &pick.key)?;
            let before = self.picks.borrow().get(&pool.id).map(|s| s.history.clone()).unwrap_or_default();
            self.set(pool, &pick.key, true);
            let mut picks = self.picks.borrow_mut();
            if let Some(st2) = picks.get_mut(&pool.id) {
                let mut h = vec![pick.key.clone()];
                h.extend(before);
                h.truncate(HISTORY);
                st2.history = h;
                st2.pos = 0;
            }
        }
        Some(pick)
    }

    /// Picks a random game (a knob press set to "random").
    pub fn shuffle(&self, pool: &Pool, last_played: Option<&HashMap<String, f64>>) -> Option<PoolItem> {
        let items = self.ordered(pool, last_played);
        let cur = self.current(pool, last_played).map(|c| c.key).unwrap_or_default();
        let pick = self.random_other(&items, &cur);
        if let Some(p) = &pick {
            self.set(pool, &p.key, false);
        }
        pick
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    fn pool() -> Pool {
        read_pools(&json!({ "pools": [
            { "id": "p1", "name": "Multi", "items": [{ "key": "s3", "name": "Charlie" }, { "key": "s1", "name": "alpha" }, { "key": "s2", "name": "Bravo" }, { "key": "s2", "name": "dupe" }, { "key": "bad" }] },
            { "id": "bad id!", "name": "x" }
        ] }))
        .remove(0)
    }

    fn picks() -> PoolPicks {
        PoolPicks::new(None, Box::new(js::random), Box::new(js::now_ms))
    }

    #[test]
    fn read_pools_cleans_up_pools_and_their_games() {
        let all = read_pools(&json!({ "pools": [{ "id": "p1", "items": [{ "key": "s1" }] }, { "id": "bad id!" }, { "id": "p1" }] }));
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name, "Pool");
        let p = pool();
        assert_eq!(p.items.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["s3", "s1", "s2"]);
        assert_eq!(p.items[0].id, "3");
        assert_eq!(p.sort, "manual");
    }

    #[test]
    fn scroll_steps_in_order_and_wraps_sorting_by_name_or_recent() {
        let pk = picks();
        let p = pool();
        assert_eq!(pk.current(&p, None).unwrap().key, "s3");
        assert_eq!(pk.turn(&p, 1, "scroll", None).unwrap().key, "s1");
        assert_eq!(pk.turn(&p, 2, "scroll", None).unwrap().key, "s3");
        assert_eq!(pk.turn(&p, -1, "scroll", None).unwrap().key, "s2");
        let by_name = Pool { sort: "name".into(), ..p.clone() };
        assert_eq!(pk.ordered(&by_name, None).iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["alpha", "Bravo", "Charlie"]);
        let played = HashMap::from([("s1".to_string(), 10.0), ("s2".to_string(), 30.0), ("s3".to_string(), 20.0)]);
        let recent = Pool { sort: "recent".into(), ..p };
        assert_eq!(pk.ordered(&recent, Some(&played)).iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["s2", "s3", "s1"]);
        assert_eq!(natural_cmp("Game 10", "game 9"), Ordering::Greater);
        assert_eq!(natural_cmp("Élan", "elan"), Ordering::Equal);
    }

    #[test]
    fn random_right_picks_something_else_left_walks_back_right_walks_forward() {
        let r = Rc::new(Cell::new(0usize));
        let seq = [0.1, 0.9, 0.5, 0.2];
        let r2 = r.clone();
        let pk = PoolPicks::new(
            None,
            Box::new(move || {
                let v = seq[r2.get() % seq.len()];
                r2.set(r2.get() + 1);
                v
            }),
            Box::new(js::now_ms),
        );
        let p = pool();
        let a = pk.current(&p, None).unwrap().key;
        let b = pk.turn(&p, 1, "random", None).unwrap().key;
        let c = pk.turn(&p, 1, "random", None).unwrap().key;
        assert_ne!(b, a);
        assert_ne!(c, b);
        assert_eq!(pk.turn(&p, -1, "random", None).unwrap().key, b);
        assert_eq!(pk.turn(&p, -1, "random", None).unwrap().key, a);
        assert_eq!(pk.turn(&p, 1, "random", None).unwrap().key, b); // forward through history again
        assert_eq!(pk.turn(&p, 1, "random", None).unwrap().key, c);
        assert_ne!(pk.turn(&p, -1, "shuffle", None).unwrap().key, c);
    }

    #[test]
    fn picks_survive_a_restart_and_record_when_they_changed() {
        let dir = std::env::temp_dir().join(format!("sb-pools-{}", js::random_hex(6)));
        let file = dir.join("pool-state.json");
        let pk = PoolPicks::new(Some(file.clone()), Box::new(js::random), Box::new(|| 100.0));
        pk.turn(&pool(), 1, "scroll", None);
        assert_eq!(pk.changed_at("p1"), 100.0);
        pk.flush();
        let again = PoolPicks::new(Some(file), Box::new(js::random), Box::new(js::now_ms));
        assert_eq!(again.current(&pool(), None).unwrap().key, "s1");
        assert_eq!(again.changed_at("p1"), 100.0);
        std::fs::remove_dir_all(dir).ok();
    }
}
