//! Saved per-game icons.
//!
//! Whenever a button's icon differs from the default (another built-in style, a custom crop,
//! SteamGridDB art), the finished icon is saved here as a picture, so the next button that gets
//! that game - from any action - starts with it. Setting a game back to the default deletes it.
//!
//! Files are named after the game so they are easy to find, e.g.
//!   Half-Life 2 (Steam 220).jpg
//!   My Emulator (non-Steam 2147483649).jpg
//! The part in brackets is what links a file to its game; the name before it is only for people.
//! Next to them, steam-buttons-icons.json remembers how each icon was made (style, crop,
//! SteamGridDB art) so it can be edited again later.
//!
//! Files may be replaced or deleted by hand: `scan` notices and reports it.

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use crate::js;
use crate::steam::home_dir;

const INDEX: &str = "steam-buttons-icons.json";
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Where plugin data normally goes for this user.
pub fn default_data_dir() -> PathBuf {
    let home = home_dir();
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let base = if cfg!(windows) {
        env("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData").join("Roaming"))
    } else if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support")
    } else {
        env("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local").join("share"))
    };
    base.join("steam-buttons")
}

pub fn default_icon_dir() -> PathBuf {
    default_data_dir().join("icons")
}

/// `path.resolve`: an absolute path, tidied up.
pub fn resolve(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 's220' / 'c220' -> 'steam:220', 'n2147483649' -> 'nonsteam:2147483649' (None for anything else)
pub fn icon_id(key: &str) -> Option<String> {
    let first = key.chars().next()?;
    let num = &key[first.len_utf8()..];
    if !js::is_digits(num, 1, 10) {
        return None;
    }
    match first {
        's' | 'c' => Some(format!("steam:{num}")),
        'n' => Some(format!("nonsteam:{num}")),
        _ => None,
    }
}

fn icon_id_ok(id: &str) -> bool {
    let num = id.strip_prefix("steam:").or_else(|| id.strip_prefix("nonsteam:"));
    num.is_some_and(|n| js::is_digits(n, 1, 10))
}

pub fn safe_name(name: &str) -> String {
    let replaced: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 0x20 { ' ' } else { c }).collect();
    let mut s = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    if s.chars().count() > 80 {
        s = s.chars().take(80).collect::<String>().trim().to_string();
    }
    if s.is_empty() { "Untitled".to_string() } else { s }
}

pub fn file_name_for(id: &str, name: &str, ext: &str) -> String {
    let (kind, num) = id.split_once(':').unwrap_or(("steam", ""));
    format!("{} ({} {num}).{ext}", safe_name(name), if kind == "nonsteam" { "non-Steam" } else { "Steam" })
}

/// Reads "Name (Steam 220).jpg": (id, where the bracket starts), or None for other files.
fn parse_file_name(name: &str) -> Option<(String, usize)> {
    let lower = name.to_ascii_lowercase();
    let stem_end = [").jpg", ").jpeg", ").png"].iter().find_map(|e| lower.strip_suffix(e).map(|s| s.len()))?;
    let open = lower[..stem_end].rfind('(')?;
    let inner = &lower[open + 1..stem_end];
    let (kind, num) = if let Some(n) = inner.strip_prefix("steam ") {
        ("steam", n)
    } else if let Some(n) = inner.strip_prefix("non-steam ") {
        ("nonsteam", n)
    } else {
        return None;
    };
    if !js::is_digits(num, 1, 10) {
        return None;
    }
    let n: u64 = num.parse().ok()?;
    Some((format!("{kind}:{n}"), open))
}

fn sha1(buf: &[u8]) -> String {
    sha1_smol::Sha1::from(buf).digest().to_string()
}

fn mtime_ms(meta: &std::fs::Metadata) -> f64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Keeps only the parts of an icon's "how it was made" record that make sense.
pub fn clean_meta(m: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(m) = m.and_then(Value::as_object) else { return out };
    if let Some(style) = m.get("iconStyle").and_then(Value::as_str) {
        if (1..=16).contains(&style.len()) && style.bytes().all(|b| b.is_ascii_lowercase()) {
            out.insert("iconStyle".into(), json!(style));
        }
    }
    for k in ["crop", "sgdb", "sgdbGame"] {
        if let Some(v) = m.get(k).filter(|v| v.is_object() || v.is_array()) {
            if v.to_string().len() < 4000 {
                out.insert(k.into(), v.clone());
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub file: String,
    pub name: String,
    pub meta: Map<String, Value>,
    pub hash: String,
    pub size: u64,
    pub mtime: f64,
    pub updated: f64,
}

impl Entry {
    fn to_json(&self) -> Value {
        json!({ "id": self.id, "file": self.file, "name": self.name, "meta": self.meta, "hash": self.hash,
            "size": self.size, "mtime": self.mtime, "updated": self.updated })
    }
}

pub struct IconStore {
    pub dir: PathBuf,
    /// id -> entry, in the order they were added.
    index: Vec<Entry>,
    loaded: bool,
    /// The folder couldn't be opened at the last look (e.g. a drive that isn't connected).
    away: bool,
}

impl IconStore {
    pub fn new(dir: PathBuf) -> Self {
        IconStore { dir, index: Vec::new(), loaded: false, away: false }
    }

    fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.away = !crate::steam::is_dir(&self.dir);
        self.index.clear();
        let Ok(bytes) = std::fs::read(self.dir.join(INDEX)) else { return };
        let Ok(raw) = serde_json::from_slice::<Value>(&bytes) else { return };
        let Some(icons) = raw.get("icons").and_then(Value::as_object) else { return };
        for e in icons.values() {
            let id = js::text(e.get("id"));
            let Some(file) = e.get("file").and_then(Value::as_str) else { continue };
            if !icon_id_ok(&id) || parse_file_name(file).is_none() || Path::new(file).file_name().map(|f| f.to_string_lossy() != file).unwrap_or(true) {
                continue;
            }
            let entry = Entry {
                id: id.clone(),
                file: file.to_string(),
                name: js::text(e.get("name")),
                meta: clean_meta(e.get("meta")),
                hash: js::text(e.get("hash")),
                size: js::num_or0(e.get("size")) as u64,
                mtime: js::num_or0(e.get("mtime")),
                updated: js::num_or0(e.get("updated")),
            };
            self.put(entry);
        }
    }

    fn put(&mut self, e: Entry) {
        if let Some(slot) = self.index.iter_mut().find(|x| x.id == e.id) {
            *slot = e;
        } else {
            self.index.push(e);
        }
    }

    fn write_index(&self) -> std::io::Result<()> {
        let mut icons = Map::new();
        for e in &self.index {
            icons.insert(e.id.clone(), e.to_json());
        }
        std::fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join(format!("{INDEX}.{}.tmp", std::process::id()));
        let mut out = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
        let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
        serde::Serialize::serialize(&json!({ "version": 1, "icons": icons }), &mut ser).map_err(std::io::Error::other)?;
        std::fs::write(&tmp, out)?;
        std::fs::rename(&tmp, self.dir.join(INDEX))
    }

    pub fn has(&mut self, id: &str) -> bool {
        self.load();
        self.index.iter().any(|e| e.id == id)
    }

    pub fn get(&mut self, id: &str) -> Option<Entry> {
        self.load();
        self.index.iter().find(|e| e.id == id).cloned()
    }

    pub fn count(&mut self) -> usize {
        self.load();
        self.index.len()
    }

    /// The icon as a data URL.
    pub fn read_data_url(&mut self, id: &str) -> Option<String> {
        let buf = self.read_buffer(id)?;
        if buf.len() as u64 > MAX_BYTES {
            return None;
        }
        let png = buf.first() == Some(&0x89);
        Some(format!("data:image/{};base64,{}", if png { "png" } else { "jpeg" }, B64.encode(&buf)))
    }

    /// Raw bytes, for icons that need scaling (files replaced by hand).
    pub fn read_buffer(&mut self, id: &str) -> Option<Vec<u8>> {
        let e = self.get(id)?;
        std::fs::read(self.dir.join(e.file)).ok()
    }

    /// Saves (or replaces) a game's icon. True if anything changed.
    ///   meta: how it was made: { iconStyle, crop, sgdb, sgdbGame }
    pub fn save(&mut self, id: &str, name: &str, data_url: &str, meta: Option<&Value>) -> bool {
        self.load();
        if !icon_id_ok(id) {
            return false;
        }
        let (ext, b64) = if let Some(d) = data_url.strip_prefix("data:image/jpeg;base64,") {
            ("jpg", d)
        } else if let Some(d) = data_url.strip_prefix("data:image/png;base64,") {
            ("png", d)
        } else {
            return false;
        };
        let body = b64.trim_end_matches('=');
        if body.is_empty() || b64.len() - body.len() > 2 || !body.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/') {
            return false;
        }
        let Ok(buf) = base64::engine::general_purpose::STANDARD_NO_PAD.decode(body) else { return false };
        if buf.is_empty() || buf.len() as u64 > MAX_BYTES {
            return false;
        }
        let hash = sha1(&buf);
        let clean = clean_meta(meta);
        let old = self.get(id);
        let file = file_name_for(id, name, ext);
        if let Some(o) = &old {
            if o.hash == hash && o.file == file && o.meta == clean {
                return false;
            }
        }
        let r = (|| -> std::io::Result<Entry> {
            std::fs::create_dir_all(&self.dir)?;
            let tmp = self.dir.join(format!(".{file}.{}.tmp", std::process::id()));
            std::fs::write(&tmp, &buf)?;
            std::fs::rename(&tmp, self.dir.join(&file))?;
            if let Some(o) = &old {
                if o.file != file {
                    let _ = std::fs::remove_file(self.dir.join(&o.file));
                }
            }
            let st = std::fs::metadata(self.dir.join(&file))?;
            Ok(Entry { id: id.into(), file: file.clone(), name: name.into(), meta: clean.clone(), hash: hash.clone(), size: st.len(), mtime: mtime_ms(&st), updated: js::now_ms() })
        })();
        match r {
            Ok(e) => {
                self.put(e);
                self.write_index().is_ok()
            }
            Err(_) => false,
        }
    }

    /// Deletes a game's saved icon. True if there was one.
    pub fn remove(&mut self, id: &str) -> bool {
        self.load();
        let Some(i) = self.index.iter().position(|e| e.id == id) else { return false };
        let old = self.index.remove(i);
        let _ = std::fs::remove_file(self.dir.join(old.file));
        let _ = self.write_index();
        true
    }

    /// Looks for icons replaced, added or deleted by hand since the last look. Gives back the
    /// games whose icon changed or went away. Cheap when nothing changed (one directory listing
    /// and a stat per icon).
    ///
    /// When the whole folder is gone (a drive that isn't connected, for example), nothing counts as
    /// deleted, and its index is read again once it is back.
    pub fn scan(&mut self) -> Vec<String> {
        self.load();
        if !crate::steam::is_dir(&self.dir) {
            self.away = true;
            return Vec::new();
        }
        let mut back = Vec::new();
        if self.away {
            let before = std::mem::take(&mut self.index);
            self.loaded = false;
            self.load();
            let same = |e: &Entry| before.iter().any(|b| b.id == e.id && b.hash == e.hash && b.meta == e.meta);
            back = self.index.iter().filter(|e| !same(e)).map(|e| e.id.clone()).collect();
        }
        let names = crate::steam::readdir(&self.dir);
        let mut seen: Vec<String> = Vec::new();
        let mut changed: Vec<Option<String>> = Vec::new();
        for file_name in names {
            let Some((id, open)) = parse_file_name(&file_name) else { continue };
            if file_name.starts_with('.') || seen.contains(&id) {
                continue; // two files for one game: the first one listed counts
            }
            let path = self.dir.join(&file_name);
            let Ok(st) = std::fs::metadata(&path) else { continue };
            if !st.is_file() || st.len() > MAX_BYTES {
                continue;
            }
            seen.push(id.clone());
            let old = self.index.iter().find(|e| e.id == id).cloned();
            let mt = mtime_ms(&st);
            if let Some(o) = &old {
                if o.file == file_name && o.size == st.len() && (o.mtime - mt).abs() < 1.0 {
                    continue;
                }
            }
            let Ok(buf) = std::fs::read(&path) else { continue };
            let hash = sha1(&buf);
            if let Some(o) = old.filter(|o| o.hash == hash) {
                // Same picture (renamed or touched): just remember the new file details.
                self.put(Entry { file: file_name.clone(), size: st.len(), mtime: mt, ..o });
                changed.push(None);
                continue;
            }
            let name = file_name[..open].trim().to_string();
            // A picture put here by hand: shown as-is, with no crop or SteamGridDB details.
            let mut meta = Map::new();
            meta.insert("iconStyle".into(), json!("saved"));
            self.put(Entry { id: id.clone(), file: file_name, name, meta, hash, size: st.len(), mtime: mt, updated: js::now_ms() });
            changed.push(Some(id));
        }
        let gone: Vec<String> = self.index.iter().filter(|e| !seen.contains(&e.id)).map(|e| e.id.clone()).collect();
        for id in gone {
            self.index.retain(|e| e.id != id);
            changed.push(Some(id));
        }
        if !changed.is_empty() {
            let _ = self.write_index(); // read-only folder: keep going
        }
        for id in changed.into_iter().flatten() {
            if !back.contains(&id) {
                back.push(id);
            }
        }
        back
    }

    /// Switches to another folder. With `move_icons`, this folder's icons (and index) are moved
    /// there first; icons already in the new folder are kept, and win over moved ones for the
    /// same game. Gives back (moved, failed).
    pub fn change_dir(&mut self, new_dir: &Path, move_icons: bool) -> (usize, usize) {
        self.load();
        let from = self.dir.clone();
        let to = resolve(new_dir);
        let (mut moved, mut failed) = (0, 0);
        if resolve(&from) == to {
            return (moved, failed);
        }
        if move_icons && !self.index.is_empty() {
            let _ = std::fs::create_dir_all(&to);
            let mut target = IconStore::new(to.clone());
            target.load();
            for e in self.index.clone() {
                if target.index.iter().any(|t| t.id == e.id) {
                    continue;
                }
                let r = (|| -> std::io::Result<Entry> {
                    let (src, dst) = (from.join(&e.file), to.join(&e.file));
                    std::fs::copy(&src, &dst)?;
                    let st = std::fs::metadata(&dst)?;
                    let _ = std::fs::remove_file(&src);
                    Ok(Entry { size: st.len(), mtime: mtime_ms(&st), ..e.clone() })
                })();
                match r {
                    Ok(ne) => {
                        target.put(ne);
                        moved += 1;
                    }
                    Err(_) => failed += 1,
                }
            }
            let _ = target.write_index();
            if failed == 0 {
                let _ = std::fs::remove_file(from.join(INDEX));
                let _ = std::fs::remove_dir(&from); // only if now empty
            } else {
                let ids: Vec<String> = target.index.iter().map(|e| e.id.clone()).collect();
                self.index.retain(|e| !ids.contains(&e.id));
                let _ = self.write_index();
            }
        }
        self.dir = to;
        self.loaded = false;
        self.load();
        (moved, failed)
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(tail: &[u8]) -> String {
        let mut b = vec![0xff, 0xd8, 0xff, 0xe0];
        b.extend(tail);
        format!("data:image/jpeg;base64,{}", B64.encode(b))
    }

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("sb-icons-{}", js::random_hex(6)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sorted(dir: &Path) -> Vec<String> {
        let mut v = crate::steam::readdir(dir);
        v.sort();
        v
    }

    #[test]
    fn ids_and_file_names() {
        assert_eq!(icon_id("s220").as_deref(), Some("steam:220"));
        assert_eq!(icon_id("c220").as_deref(), Some("steam:220"));
        assert_eq!(icon_id("n2147483649").as_deref(), Some("nonsteam:2147483649"));
        assert_eq!(icon_id("x1"), None);
        assert_eq!(file_name_for("steam:220", "Half-Life 2", "jpg"), "Half-Life 2 (Steam 220).jpg");
        assert_eq!(file_name_for("nonsteam:5", "My: Emu/lator?", "png"), "My Emu lator (non-Steam 5).png");
        assert_eq!(safe_name("..."), "Untitled");
        assert_eq!(parse_file_name("Whatever (NON-STEAM 77).PNG"), Some(("nonsteam:77".into(), 9)));
        assert_eq!(parse_file_name("notes.txt"), None);
    }

    #[test]
    fn save_rename_skip_identical_remove() {
        let dir = tmp();
        let mut s = IconStore::new(dir.clone());
        let fit = json!({ "iconStyle": "fit" });
        assert!(s.save("steam:220", "Half-Life 2", &jpeg(&[1, 2, 3]), Some(&fit)));
        assert!(!s.save("steam:220", "Half-Life 2", &jpeg(&[1, 2, 3]), Some(&fit)));
        assert!(dir.join("Half-Life 2 (Steam 220).jpg").exists());
        let custom = json!({ "iconStyle": "custom", "crop": { "x": 0.5, "y": 0.5, "z": 1, "r": 0 } });
        assert!(s.save("steam:220", "Half-Life 2: Remastered", &jpeg(&[9, 9, 9]), Some(&custom)));
        assert_eq!(sorted(&dir), ["Half-Life 2 Remastered (Steam 220).jpg", "steam-buttons-icons.json"]);
        let mut again = IconStore::new(dir.clone());
        assert_eq!(again.get("steam:220").unwrap().meta["iconStyle"], "custom");
        assert_eq!(again.read_data_url("steam:220").unwrap(), jpeg(&[9, 9, 9]));
        assert!(again.remove("steam:220"));
        assert_eq!(sorted(&dir), ["steam-buttons-icons.json"]);
        assert!(!s.save("steam:1", "x", "data:text/html;base64,AAAA", None));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn scan_notices_files_replaced_added_and_deleted_by_hand() {
        let dir = tmp();
        let mut s = IconStore::new(dir.clone());
        s.save("steam:10", "Ten", &jpeg(&[1]), Some(&json!({ "iconStyle": "fit" })));
        assert!(s.scan().is_empty());
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("Ten (Steam 10).jpg"), [0xff, 0xd8, 0xff, 0xe0, 7]).unwrap();
        std::fs::write(dir.join("Whatever I like (non-Steam 77).png"), [0x89, 0x50, 0x4e, 0x47]).unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let mut seen = s.scan();
        seen.sort();
        assert_eq!(seen, ["nonsteam:77", "steam:10"]);
        assert_eq!(s.get("steam:10").unwrap().meta["iconStyle"], "saved");
        assert_eq!(s.get("nonsteam:77").unwrap().name, "Whatever I like");
        std::fs::remove_file(dir.join("Ten (Steam 10).jpg")).unwrap();
        assert_eq!(s.scan(), ["steam:10"]);
        assert!(!s.has("steam:10"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_folder_that_goes_away_for_a_while_loses_nothing() {
        let (dir, elsewhere) = (tmp(), tmp().join("moved"));
        let mut s = IconStore::new(dir.clone());
        let custom = json!({ "iconStyle": "custom", "crop": { "x": 0.5, "y": 0.5, "z": 1, "r": 0 } });
        s.save("steam:10", "Ten", &jpeg(&[1]), Some(&custom));
        std::fs::rename(&dir, &elsewhere).unwrap(); // the drive is unplugged
        assert!(s.scan().is_empty());
        assert!(s.has("steam:10"));
        let mut started_without_it = IconStore::new(dir.clone());
        assert!(started_without_it.scan().is_empty());
        std::fs::rename(&elsewhere, &dir).unwrap(); // and plugged in again
        assert!(s.scan().is_empty(), "nothing changed in it");
        assert_eq!(started_without_it.scan(), ["steam:10"]);
        for store in [&mut s, &mut started_without_it, &mut IconStore::new(dir.clone())] {
            assert_eq!(store.get("steam:10").unwrap().meta["iconStyle"], "custom");
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn change_dir_moves_icons_keeping_ones_already_there() {
        let (a, b) = (tmp(), tmp());
        let fit = json!({ "iconStyle": "fit" });
        let mut s = IconStore::new(a.clone());
        s.save("steam:1", "One", &jpeg(&[1]), Some(&fit));
        s.save("steam:2", "Two", &jpeg(&[1]), Some(&fit));
        let mut other = IconStore::new(b.clone());
        other.save("steam:2", "Two", &jpeg(&[2]), Some(&json!({ "iconStyle": "icon" })));
        assert_eq!(s.change_dir(&b, true), (1, 0));
        assert_eq!(s.dir, resolve(&b));
        assert_eq!(s.get("steam:2").unwrap().meta["iconStyle"], "icon");
        assert!(s.has("steam:1"));
        // The old folder's copy of an icon the new folder already had is left alone.
        assert_eq!(sorted(&a), ["Two (Steam 2).jpg"]);
        std::fs::remove_dir_all(a).ok();
        std::fs::remove_dir_all(b).ok();
    }
}
