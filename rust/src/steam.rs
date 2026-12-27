//! Finds the Steam install and builds a list of everything launchable:
//!   - installed games/programs   steamapps/appmanifest_*.acf (every library folder)
//!   - owned but not installed    appinfo.vdf names for ids found in Steam's local caches
//!   - non-Steam shortcuts        userdata/<id>/config/shortcuts.vdf
//!
//! Only ONE Steam account is read: the one that signed in most recently
//! (loginusers.vdf, MostRecent=1). That account's shortcuts, collections and artwork are used.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::http::Http;
use crate::vdf::{self, Kv, ci, num_of, text_of};

pub const STEAMID64_BASE: u64 = 76561197960265728;

const ALLOWED_TYPES: [&str; 5] = ["game", "application", "demo", "beta", "mod"];
const EXCLUDED_IDS: [u32; 1] = [228980]; // Steamworks Common Redistributables
const IMAGE_EXT: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

// ----------------------------------------------------------------- helpers

pub fn exists(p: &Path) -> bool {
    std::fs::metadata(p).is_ok()
}
pub fn is_dir(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}
/// Modification time in milliseconds (0 when the file can't be read).
pub fn mtime(p: &Path) -> f64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}
/// File names in a folder, sorted (none when it can't be read).
pub fn readdir(p: &Path) -> Vec<String> {
    let mut names: Vec<String> = match std::fs::read_dir(p) {
        Ok(rd) => rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    names
}
fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// The real path, without the `\\?\` prefix Windows adds.
pub fn real_path(p: &Path) -> Option<PathBuf> {
    let r = std::fs::canonicalize(p).ok()?;
    Some(strip_verbatim(r))
}

pub fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if rest.as_bytes().get(1) == Some(&b':') {
            return PathBuf::from(rest);
        }
    }
    p
}

pub fn home_dir() -> PathBuf {
    #[allow(deprecated)]
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// `Number(x) >>> 0`.
pub fn to_uint32(f: f64) -> u32 {
    if !f.is_finite() {
        return 0;
    }
    (f.trunc().rem_euclid(4294967296.0)) as u32
}

/// A whole number from 0 to 2^32 - 1, if `f` is one.
fn as_u32(f: f64) -> Option<u32> {
    (f.is_finite() && f.fract() == 0.0 && (0.0..=4294967295.0).contains(&f)).then_some(f as u32)
}

/// A set that remembers the order things were added in.
#[derive(Default, Clone)]
pub struct OrderedSet {
    pub list: Vec<u32>,
    seen: HashSet<u32>,
}
impl OrderedSet {
    pub fn add(&mut self, v: u32) {
        if self.seen.insert(v) {
            self.list.push(v);
        }
    }
}

#[cfg(windows)]
fn reg_string(root: winreg::HKEY, key: &str, name: &str) -> Option<String> {
    let k = winreg::RegKey::predef(root).open_subkey(key).ok()?;
    let v: String = k.get_value(name).ok()?;
    let v = v.trim().to_string();
    (!v.is_empty()).then_some(v)
}

// --------------------------------------------------------- locating Steam

fn candidate_roots() -> Vec<PathBuf> {
    let mut c = Vec::new();
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        for (root, key) in [
            (HKEY_CURRENT_USER, r"Software\Valve\Steam"),
            (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam"),
            (HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam"),
        ] {
            if let Some(v) = reg_string(root, key, "SteamPath").or_else(|| reg_string(root, key, "InstallPath")) {
                c.push(PathBuf::from(v.replace('/', "\\")));
            }
        }
        for base in [
            std::env::var("ProgramFiles(x86)").ok(),
            std::env::var("ProgramFiles").ok(),
            Some(r"C:\Program Files (x86)".to_string()),
            Some(r"C:\Program Files".to_string()),
        ]
        .into_iter()
        .flatten()
        {
            c.push(Path::new(&base).join("Steam"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        c.push(home_dir().join("Library").join("Application Support").join("Steam"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let home = home_dir();
        for rel in [
            ".local/share/Steam",
            ".steam/steam",
            ".steam/root",
            ".steam/debian-installation",
            ".var/app/com.valvesoftware.Steam/.local/share/Steam",
            ".var/app/com.valvesoftware.Steam/data/Steam",
            "snap/steam/common/.local/share/Steam",
        ] {
            c.push(home.join(rel));
        }
    }
    c
}

fn looks_like_steam(p: &Path) -> bool {
    is_dir(p) && (is_dir(&p.join("steamapps")) || exists(&p.join("config").join("loginusers.vdf")) || is_dir(&p.join("userdata")))
}

/// The Steam folder: the custom one when given (None if it doesn't look like Steam), else the
/// most recently used install found in the usual places.
pub fn locate_steam(custom_path: &str) -> Option<PathBuf> {
    let custom = custom_path.trim();
    if !custom.is_empty() {
        let p = PathBuf::from(custom);
        return looks_like_steam(&p).then_some(p);
    }
    let mut seen = HashSet::new();
    let mut found: Vec<(PathBuf, f64)> = Vec::new();
    for p in candidate_roots() {
        let Some(real) = real_path(&p) else { continue };
        if seen.contains(&real) || !looks_like_steam(&real) {
            continue;
        }
        seen.insert(real.clone());
        let score = mtime(&real.join("config").join("loginusers.vdf")).max(mtime(&real.join("steamapps")));
        found.push((real, score));
    }
    found.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    found.into_iter().next().map(|(p, _)| p)
}

pub struct User {
    pub account_id: String,
    pub name: String,
    pub dir: PathBuf,
}

fn find_user(root: &Path) -> Option<User> {
    let userdata = root.join("userdata");
    let mut dirs: Vec<String> = readdir(&userdata)
        .into_iter()
        .filter(|d| crate::js::is_digits(d, 1, 64) && d != "0" && is_dir(&userdata.join(d)))
        .collect();
    let mut best: Option<(f64, String, String, String)> = None;
    // On Windows, Steam's registry names the signed-in account, so loginusers.vdf (account names
    // and sign-in data) is never opened there: antivirus behaviour rules treat an unknown program
    // reading it as a password stealer.
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        let active = winreg::RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Valve\Steam\ActiveProcess")
            .and_then(|k| k.get_value::<u32, _>("ActiveUser"))
            .unwrap_or(0)
            .to_string();
        if dirs.contains(&active) {
            best = Some((0.0, active, String::new(), String::new()));
        }
    }
    #[cfg(windows)]
    let login_users: Result<Kv, vdf::VdfError> = Err(vdf::VdfError(String::new()));
    #[cfg(not(windows))]
    let login_users = vdf::read_text_file(&root.join("config").join("loginusers.vdf"));
    if let Ok(v) = login_users {
        if let Some(users) = v.ci("users") {
            for (sid, u) in users.entries() {
                if !crate::js::is_digits(sid, 17, 17) {
                    continue;
                }
                let Ok(n) = sid.parse::<i128>() else { continue };
                let account_id = (n - STEAMID64_BASE as i128).to_string();
                let most_recent = matches!(u.ci("MostRecent"), Some(Kv::Str(s)) if s == "1");
                let score = if most_recent { 1e13 } else { 0.0 } + num_of(u.ci("Timestamp"));
                if dirs.contains(&account_id) && best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, account_id, sid.clone(), text_of(u.ci("PersonaName"))));
                }
            }
        }
    }
    let (account_id, name) = match best {
        Some((_, a, _, n)) if !n.is_empty() => (a, n),
        Some((_, a, _, _)) => {
            let n = persona_name(&userdata.join(&a));
            (a, n)
        }
        None => {
            if dirs.is_empty() {
                return None;
            }
            let lc = |d: &String| mtime(&userdata.join(d).join("config").join("localconfig.vdf"));
            dirs.sort_by(|a, b| lc(b).partial_cmp(&lc(a)).unwrap_or(std::cmp::Ordering::Equal));
            let n = persona_name(&userdata.join(&dirs[0]));
            (dirs[0].clone(), n)
        }
    };
    let dir = userdata.join(&account_id);
    Some(User { account_id, name, dir })
}

/// The account's display name as saved in its own localconfig.vdf ("" if not found).
fn persona_name(user_dir: &Path) -> String {
    vdf::read_text_file(&user_dir.join("config").join("localconfig.vdf"))
        .map(|v| text_of(v.ci_path(&["UserLocalConfigStore", "friends", "PersonaName"])))
        .unwrap_or_default()
}

fn library_folders(root: &Path) -> Vec<PathBuf> {
    let mut set = vec![root.to_path_buf()];
    for name in ["steamapps", "SteamApps"] {
        let Ok(v) = vdf::read_text_file(&root.join(name).join("libraryfolders.vdf")) else { continue };
        let lf = v.ci("libraryfolders").filter(|x| x.truthy()).unwrap_or(&v);
        for (k, val) in lf.entries() {
            if !crate::js::is_digits(k, 1, 64) {
                continue;
            }
            let p = match val {
                Kv::Str(s) => s.clone(),
                other => text_of(other.ci("path")),
            };
            if !p.is_empty() {
                let pb = PathBuf::from(p);
                if !set.contains(&pb) {
                    set.push(pb);
                }
            }
        }
        break;
    }
    set
}

// ---------------------------------------------------------- data sources

struct Installed {
    id: u32,
    name: String,
    installed: bool,
}

fn manifest_id(file: &str) -> Option<&str> {
    let lower = file.to_ascii_lowercase();
    if !lower.starts_with("appmanifest_") || !lower.ends_with(".acf") {
        return None;
    }
    let id = &file["appmanifest_".len()..file.len() - 4];
    crate::js::is_digits(id, 1, 64).then_some(id)
}

/// Installed apps by id, in the order they were found.
fn read_installed(libs: &[PathBuf]) -> Vec<Installed> {
    let mut out: Vec<Installed> = Vec::new();
    for lib in libs {
        for sa in ["steamapps", "SteamApps"] {
            let dir = lib.join(sa);
            if !is_dir(&dir) {
                continue;
            }
            for f in readdir(&dir) {
                let Some(file_id) = manifest_id(&f) else { continue };
                let Ok(v) = vdf::read_text_file(&dir.join(&f)) else { continue };
                let Some(st) = v.ci("AppState").filter(|s| s.truthy()) else { continue };
                let appid = st.ci("appid").filter(|x| x.truthy()).map(|x| x.num()).unwrap_or_else(|| crate::js::str_number(file_id));
                let Some(id) = as_u32(appid) else { continue };
                let flags = num_of(st.ci("StateFlags"));
                let flags = if flags.is_finite() { flags as i64 } else { 0 };
                let mut name = text_of(st.ci("name"));
                if name.is_empty() {
                    name = text_of(st.ci_path(&["UserConfig", "name"]));
                }
                if name.is_empty() {
                    name = text_of(st.ci("installdir"));
                }
                let rec = Installed { id, name, installed: flags & 4 == 4 };
                if let Some(slot) = out.iter_mut().find(|x| x.id == id) {
                    *slot = rec;
                } else {
                    out.push(rec);
                }
            }
        }
    }
    out
}

/// CRC-32 (the zip / PNG one).
pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (n, slot) in t.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb88320 ^ (c >> 1) } else { c >> 1 };
            }
            *slot = c;
        }
        t
    });
    let mut c = 0xffffffffu32;
    for &b in data {
        c = t[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    c ^ 0xffffffff
}

pub struct Shortcut {
    pub appid: u32,
    pub name: String,
    pub icon: String,
    pub last_played: u32,
}

pub fn read_shortcuts(user_dir: Option<&Path>) -> Vec<Shortcut> {
    let mut out = Vec::new();
    let Some(user_dir) = user_dir else { return out };
    let Ok(buf) = std::fs::read(user_dir.join("config").join("shortcuts.vdf")) else { return out };
    let Ok((root, _)) = vdf::parse_binary(&buf, 0, None) else { return out };
    let list = root.ci("shortcuts").filter(|x| x.truthy()).unwrap_or(&root);
    for (_, entry) in list.entries() {
        if !entry.is_obj() {
            continue;
        }
        let name = text_of(entry.ci("AppName"));
        let exe = text_of(entry.ci("Exe"));
        if name.is_empty() {
            continue;
        }
        if num_of(entry.ci("IsHidden")) == 1.0 {
            continue;
        }
        let appid = match entry.ci("appid") {
            None => crc32(format!("{exe}{name}").as_bytes()) | 0x80000000,
            Some(v) => to_uint32(v.num()),
        };
        out.push(Shortcut { appid, name, icon: text_of(entry.ci("icon")), last_played: to_uint32(num_of(entry.ci("LastPlayTime"))) });
    }
    out
}

/// 64-bit game id used by steam://rungameid/ for non-Steam shortcuts.
pub fn shortcut_game_id(appid32: u32) -> String {
    (((appid32 as u64) << 32) | 0x02000000).to_string()
}

/// App ids that the signed-in user's own config files mention: per-app library cache,
/// collections and localconfig.vdf. Used to find owned-but-not-installed titles.
fn scan_user_app_ids(user_dir: Option<&Path>) -> OrderedSet {
    let mut ids = OrderedSet::default();
    let Some(user_dir) = user_dir else { return ids };
    let add_num = |ids: &mut OrderedSet, v: f64| {
        if let Some(n) = as_u32(v) {
            ids.add(n);
        }
    };

    // 1. Collections (cloud-synced)
    let cloud = user_dir.join("config").join("cloudstorage");
    for f in readdir(&cloud) {
        let l = f.to_ascii_lowercase();
        let ok = l.starts_with("cloud-storage-namespace-")
            && l.ends_with(".json")
            && crate::js::is_digits(&l["cloud-storage-namespace-".len()..l.len() - 5], 1, 64);
        if !ok {
            continue;
        }
        let Some(Value::Array(arr)) = read_json(&cloud.join(&f)) else { continue };
        for item in &arr {
            let Some(item) = item.as_array().filter(|a| a.len() >= 2) else { continue };
            let empty = Value::Object(Default::default());
            let entry = if crate::js::truthy(item.get(1)) { &item[1] } else { &empty };
            let deleted = crate::js::truthy(entry.get("is_deleted"));
            let key = crate::js::text(item.first());
            let Some(value) = entry.get("value").and_then(Value::as_str) else { continue };
            if deleted || !crate::js::starts_with_ci(&key, "user-collections.") {
                continue;
            }
            if let Ok(col) = serde_json::from_str::<Value>(value) {
                if let Some(added) = col.get("added").and_then(Value::as_array) {
                    for id in added {
                        add_num(&mut ids, crate::js::number(Some(id)));
                    }
                }
            }
        }
    }

    // 2. Per-app JSON cache
    for f in readdir(&user_dir.join("config").join("librarycache")) {
        let l = f.to_ascii_lowercase();
        if let Some(stem) = l.strip_suffix(".json") {
            if crate::js::is_digits(stem, 1, 64) {
                add_num(&mut ids, crate::js::str_number(stem));
            }
        }
    }

    // 3. localconfig.vdf (per-app settings)
    if let Ok(lc) = vdf::read_text_file(&user_dir.join("config").join("localconfig.vdf")) {
        if let Some(apps) = lc.ci_path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"]) {
            for (id, _) in apps.entries() {
                if crate::js::is_digits(id, 1, 64) {
                    add_num(&mut ids, crate::js::str_number(id));
                }
            }
        }
    }
    ids
}

// --------------------------------------------------------------- artwork

/// Width and height of a PNG or JPEG, from its first bytes.
pub fn image_size(buf: &[u8]) -> Option<(u32, u32)> {
    if buf.len() > 24 && buf[0] == 0x89 && &buf[1..4] == b"PNG" {
        let w = u32::from_be_bytes(buf[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(buf[20..24].try_into().ok()?);
        return Some((w, h));
    }
    if buf.len() > 4 && buf[0] == 0xff && buf[1] == 0xd8 {
        let mut p = 2;
        while p + 9 < buf.len() {
            if buf[p] != 0xff {
                p += 1;
                continue;
            }
            let m = buf[p + 1];
            if m == 0xd8 || m == 0x01 || (0xd0..=0xd7).contains(&m) || m == 0xff {
                p += if m == 0xff { 1 } else { 2 };
                continue;
            }
            let len = u16::from_be_bytes([buf[p + 2], buf[p + 3]]) as usize;
            if (0xc0..=0xcf).contains(&m) && m != 0xc4 && m != 0xc8 && m != 0xcc {
                let h = u16::from_be_bytes([buf[p + 5], buf[p + 6]]) as u32;
                let w = u16::from_be_bytes([buf[p + 7], buf[p + 8]]) as u32;
                return Some((w, h));
            }
            p += 2 + len;
        }
    }
    None
}

fn size_of_file(file: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let f = std::fs::File::open(file).ok()?;
    let mut b = Vec::with_capacity(256 * 1024);
    f.take(256 * 1024).read_to_end(&mut b).ok()?;
    image_size(&b)
}

fn classify(size: Option<(u32, u32)>) -> Option<&'static str> {
    let (w, h) = size?;
    let (wf, hf) = (w as f64, h as f64);
    if w.max(h) <= 128 {
        return Some("icon");
    }
    if w >= 200 && hf / wf >= 1.3 && hf / wf <= 1.7 {
        return Some("portrait");
    }
    if w >= 300 && wf / hf >= 1.9 && wf / hf <= 2.4 {
        return Some("header");
    }
    None
}

fn named(kind: &str) -> &'static [&'static str] {
    match kind {
        "portrait" => &["library_600x900", "library_capsule", "portrait"],
        "header" => &["header", "library_header"],
        "icon" => &["icon"],
        _ => &[],
    }
}

/// Lowercase extension without the dot ("" for none, or for dot-files like ".png").
pub fn ext_of(name: &str) -> String {
    Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

struct ImageFile {
    base: String,
    full: PathBuf,
}

fn walk_images(dir: &Path, depth: u32) -> Vec<ImageFile> {
    let mut out = Vec::new();
    for name in readdir(dir) {
        let full = dir.join(&name);
        let ext = ext_of(&name);
        if IMAGE_EXT.contains(&ext.as_str()) {
            let base = name[..name.len() - ext.len() - 1].to_lowercase();
            out.push(ImageFile { base, full });
        } else if depth > 0 && is_dir(&full) {
            out.extend(walk_images(&full, depth - 1));
        }
    }
    out
}

fn is_hash_name(s: &str) -> bool {
    s.len() >= 20 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Finds a game's artwork among Steam's files.
pub struct ArtFinder {
    cache_dir: PathBuf,
    grid_dir: Option<PathBuf>,
    flat: RefCell<Option<HashSet<String>>>,
    grid: RefCell<Option<HashSet<String>>>,
    dims: RefCell<HashMap<PathBuf, Option<&'static str>>>,
}

impl ArtFinder {
    fn new(root: &Path, user_dir: Option<&Path>) -> Self {
        ArtFinder {
            cache_dir: root.join("appcache").join("librarycache"),
            grid_dir: user_dir.map(|u| u.join("config").join("grid")),
            flat: RefCell::new(None),
            grid: RefCell::new(None),
            dims: RefCell::new(HashMap::new()),
        }
    }

    /// Looks at the folders again next time (files may have been added).
    pub fn forget(&self) {
        *self.flat.borrow_mut() = None;
        *self.grid.borrow_mut() = None;
        self.dims.borrow_mut().clear();
    }

    fn in_flat(&self, name: &str) -> bool {
        let mut f = self.flat.borrow_mut();
        f.get_or_insert_with(|| readdir(&self.cache_dir).into_iter().collect()).contains(name)
    }

    fn in_grid(&self, name: &str) -> bool {
        let mut g = self.grid.borrow_mut();
        g.get_or_insert_with(|| self.grid_dir.as_deref().map(|d| readdir(d).into_iter().collect()).unwrap_or_default())
            .contains(name)
    }

    /// The best local file for `kind` ("portrait", "header" or "icon"), if there is one.
    pub fn find_local(&self, appid: u32, kind: &str, extra_icon: &str) -> Option<PathBuf> {
        // 1. User-set custom artwork (Steam's grid folder)
        if let Some(grid_dir) = &self.grid_dir {
            let suffix = match kind {
                "portrait" => "p",
                "header" => "",
                "icon" => "_icon",
                _ => return None,
            };
            for ext in [".png", ".jpg", ".jpeg", ".webp"] {
                let name = format!("{appid}{suffix}{ext}");
                if self.in_grid(&name) {
                    return Some(grid_dir.join(name));
                }
            }
        }

        // 2. Older flat layout: <appid>_library_600x900.jpg
        let flat_names: &[&str] = match kind {
            "portrait" => &["_library_600x900.jpg", "_library_600x900.png"],
            "header" => &["_header.jpg", "_library_header.jpg", "_header.png"],
            "icon" => &["_icon.jpg", "_icon.png"],
            _ => &[],
        };
        for suffix in flat_names {
            let name = format!("{appid}{suffix}");
            if self.in_flat(&name) {
                return Some(self.cache_dir.join(name));
            }
        }

        // 3. Newer layout: librarycache/<appid>/ (files may be named or hashed)
        let dir = self.cache_dir.join(appid.to_string());
        if is_dir(&dir) {
            let files = walk_images(&dir, 2);
            for f in &files {
                if named(kind).contains(&f.base.as_str()) {
                    return Some(f.full.clone());
                }
            }
            for f in &files {
                if !is_hash_name(&f.base) {
                    continue;
                }
                let class = *self.dims.borrow_mut().entry(f.full.clone()).or_insert_with(|| classify(size_of_file(&f.full)));
                if class == Some(kind) {
                    return Some(f.full.clone());
                }
            }
        }

        // 4. The shortcut's own icon path
        if kind == "icon" && !extra_icon.is_empty() && IMAGE_EXT.contains(&ext_of(extra_icon).as_str()) && exists(Path::new(extra_icon)) {
            return Some(PathBuf::from(extra_icon));
        }
        None
    }
}

// -------------------------------------------------------------- scanning

/// One launchable title.
#[derive(Debug, Clone, PartialEq)]
pub struct Game {
    /// 's<appid>' Steam app, 'n<appid>' non-Steam shortcut, 'c<appid>' AppID typed in by hand.
    pub key: String,
    /// "steam" or "nonsteam".
    pub kind: String,
    pub id: String,
    pub appid: u32,
    pub name: String,
    pub installed: bool,
    /// Non-Steam shortcuts: their own icon file.
    pub icon: String,
}

impl Game {
    /// The record the inspector and the URL helpers understand.
    pub fn public(&self) -> Value {
        json!({ "key": self.key, "kind": self.kind, "id": self.id, "name": self.name, "installed": self.installed })
    }
}

/// What a scan learned about where things are, for later lookups.
pub struct ScanCtx {
    pub root: PathBuf,
    pub user_dir: Option<PathBuf>,
    pub libs: Vec<PathBuf>,
    pub finder: ArtFinder,
}

pub struct ScanResult {
    pub games: Vec<Game>,
    pub meta: serde_json::Map<String, Value>,
    pub ctx: Option<ScanCtx>,
}

fn excluded_name(name: &str) -> bool {
    let l = name.to_lowercase();
    if let Some(rest) = l.strip_prefix("proton") {
        match rest.chars().next() {
            None => return true,
            Some(c) if !(c.is_ascii_alphanumeric() || c == '_') => return true,
            _ => {}
        }
    }
    ["steam linux runtime", "steamworks common redistributables", "steam controller configs", "steamvr media player"]
        .iter()
        .any(|p| l.starts_with(p))
}

pub fn path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Scans the Steam install (`steam_path`: a custom folder, or "" to look in the usual places).
pub fn scan_library(steam_path: &str) -> ScanResult {
    let mut warnings: Vec<String> = Vec::new();
    let Some(root) = locate_steam(steam_path) else {
        let error = if steam_path.is_empty() { "not_found" } else { "not_found_custom" };
        let mut meta = serde_json::Map::new();
        meta.insert("error".into(), json!(error));
        meta.insert("warnings".into(), json!(warnings));
        return ScanResult { games: vec![], meta, ctx: None };
    };

    let user = find_user(&root);
    if user.is_none() {
        warnings.push("No Steam user profile found under userdata/. Non-Steam games and custom names are unavailable.".into());
    }
    let user_dir = user.as_ref().map(|u| u.dir.clone());

    let libs = library_folders(&root);
    let installed = read_installed(&libs);
    let user_app_ids = scan_user_app_ids(user_dir.as_deref());
    let shortcuts = read_shortcuts(user_dir.as_deref());

    // Candidate owned ids (installed + anything the local caches mention)
    let mut cache_ids = user_app_ids.clone();
    // Manifests that aren't fully installed (queued, paused, updating) are still owned.
    for app in &installed {
        if !app.installed {
            cache_ids.add(app.id);
        }
    }
    for name in readdir(&root.join("appcache").join("librarycache")) {
        let digits: String = name.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            continue;
        }
        let next = name[digits.len()..].chars().next();
        if matches!(next, None | Some('_') | Some('.')) {
            if let Some(n) = as_u32(crate::js::str_number(&digits)) {
                cache_ids.add(n);
            }
        }
    }

    let mut wanted: HashSet<u32> = installed.iter().map(|a| a.id).collect();
    wanted.extend(cache_ids.list.iter().copied());
    let info = vdf::read_app_info(&root.join("appcache").join("appinfo.vdf"), &wanted);
    let info_of = |id: u32| -> Option<(String, String)> {
        let common = ci(info.get(&id), "common").filter(|c| c.truthy())?;
        Some((text_of(common.ci("name")), text_of(common.ci("type")).to_lowercase()))
    };

    let mut games: Vec<Game> = Vec::new();
    let mut keys: HashSet<String> = HashSet::new();
    let mut add = |games: &mut Vec<Game>, g: Game| {
        if keys.insert(g.key.clone()) {
            games.push(g);
        }
    };
    let steam_game = |id: u32, name: String, installed: bool| Game {
        key: format!("s{id}"),
        kind: "steam".into(),
        id: id.to_string(),
        appid: id,
        name,
        installed,
        icon: String::new(),
    };

    for app in &installed {
        if !app.installed {
            continue;
        }
        let i = info_of(app.id);
        if EXCLUDED_IDS.contains(&app.id) {
            continue;
        }
        if let Some((_, ty)) = &i {
            if !ty.is_empty() && !ALLOWED_TYPES.contains(&ty.as_str()) {
                continue;
            }
        }
        let name = if !app.name.is_empty() { app.name.clone() } else { i.map(|x| x.0).unwrap_or_default() };
        if name.is_empty() || excluded_name(&name) {
            continue;
        }
        add(&mut games, steam_game(app.id, name, true));
    }

    for &id in &cache_ids.list {
        if installed.iter().any(|a| a.id == id && a.installed) {
            continue;
        }
        if EXCLUDED_IDS.contains(&id) {
            continue;
        }
        let Some((name, ty)) = info_of(id) else { continue };
        if name.is_empty() || !ALLOWED_TYPES.contains(&ty.as_str()) || excluded_name(&name) {
            continue;
        }
        add(&mut games, steam_game(id, name, false));
    }

    for s in shortcuts {
        add(
            &mut games,
            Game {
                key: format!("n{}", s.appid),
                kind: "nonsteam".into(),
                id: shortcut_game_id(s.appid),
                appid: s.appid,
                name: s.name,
                installed: true,
                icon: s.icon,
            },
        );
    }

    let count = |f: &dyn Fn(&Game) -> bool| games.iter().filter(|g| f(g)).count();
    let mut meta = serde_json::Map::new();
    meta.insert("steamRoot".into(), json!(path_text(&root)));
    meta.insert("user".into(), user.as_ref().map(|u| json!({ "name": u.name, "accountId": u.account_id })).unwrap_or(Value::Null));
    meta.insert("libraryFolders".into(), json!(libs.len()));
    meta.insert(
        "counts".into(),
        json!({
            "installed": count(&|g| g.kind == "steam" && g.installed),
            "notInstalled": count(&|g| !g.installed),
            "nonSteam": count(&|g| g.kind == "nonsteam"),
        }),
    );
    meta.insert("appInfoEntries".into(), json!(info.len()));
    meta.insert("warnings".into(), json!(warnings));
    let finder = ArtFinder::new(&root, user_dir.as_deref());
    ScanResult { games, meta, ctx: Some(ScanCtx { root, user_dir, libs, finder }) }
}

// -------------------------------------------------------- recently played

fn manifest_files(libs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for lib in libs {
        for sa in ["steamapps", "SteamApps"] {
            let dir = lib.join(sa);
            for f in readdir(&dir) {
                if manifest_id(&f).is_some() {
                    out.push(dir.join(f));
                }
            }
        }
    }
    out
}

/// When each title was last played, in Unix seconds, keyed like the library ('s<appid>' for
/// Steam apps, 'n<appid>' for non-Steam shortcuts). Steam keeps this in several files and
/// doesn't always write all of them straight away, so the latest of them wins:
///   - userdata/<id>/config/localconfig.vdf   apps/<appid>/LastPlayed
///   - steamapps/appmanifest_<appid>.acf       LastPlayed (installed games, every library)
///   - userdata/<id>/config/shortcuts.vdf      LastPlayTime (non-Steam shortcuts)
pub fn read_last_played(ctx: &ScanCtx) -> HashMap<String, f64> {
    let mut out: HashMap<String, f64> = HashMap::new();
    let mut note = |key: String, t: f64| {
        let t = if t.is_nan() { 0.0 } else { t };
        if t > 0.0 && t > *out.get(&key).unwrap_or(&0.0) {
            out.insert(key, t);
        }
    };
    if let Some(user_dir) = &ctx.user_dir {
        if let Ok(lc) = vdf::read_text_file(&user_dir.join("config").join("localconfig.vdf")) {
            if let Some(apps) = lc.ci_path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"]) {
                for (id, app) in apps.entries() {
                    if crate::js::is_digits(id, 1, 64) {
                        let t = app.ci("LastPlayed").map(|v| v.num()).unwrap_or(0.0);
                        note(format!("s{}", crate::js::num_text(crate::js::str_number(id))), t);
                    }
                }
            }
        }
        for s in read_shortcuts(Some(user_dir)) {
            note(format!("n{}", s.appid), s.last_played as f64);
        }
    }
    for f in manifest_files(&ctx.libs) {
        if let Ok(v) = vdf::read_text_file(&f) {
            if let Some(st) = v.ci("AppState").filter(|s| s.truthy()) {
                let id = st.ci("appid").map(|v| v.num()).unwrap_or(f64::NAN);
                note(format!("s{}", crate::js::num_text(id)), st.ci("LastPlayed").map(|v| v.num()).unwrap_or(0.0));
            }
        }
    }
    out
}

/// A cheap fingerprint of the files `read_last_played` reads: it changes when any of them does.
pub fn last_played_signature(ctx: &ScanCtx) -> String {
    let mut files = manifest_files(&ctx.libs);
    if let Some(u) = &ctx.user_dir {
        files.push(u.join("config").join("localconfig.vdf"));
        files.push(u.join("config").join("shortcuts.vdf"));
    }
    let times: Vec<String> = files.iter().map(|f| format!("{}", mtime(f))).collect();
    format!("{}#{}", times.join(","), files.len())
}

/// The Steam app that is running right now (0 if none), from Steam's registry: the Windows
/// registry, or registry.vdf on Linux / macOS. Used so a game shows up as most recent as soon
/// as it starts, before Steam gets round to saving its play times.
pub fn running_app_id(root: &Path) -> u32 {
    #[cfg(windows)]
    {
        let _ = root;
        use winreg::enums::HKEY_CURRENT_USER;
        winreg::RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Valve\Steam")
            .and_then(|k| k.get_value::<u32, _>("RunningAppID"))
            .unwrap_or(0)
    }
    #[cfg(not(windows))]
    {
        let home = home_dir();
        let candidates = [
            home.join(".steam").join("registry.vdf"),
            home.join(".var/app/com.valvesoftware.Steam/.steam/registry.vdf"),
            root.join("registry.vdf"),
            root.join("..").join("registry.vdf"),
        ];
        let mut best: Option<(&PathBuf, f64)> = None;
        for f in &candidates {
            let t = mtime(f);
            if t > 0.0 && best.is_none_or(|b| t > b.1) {
                best = Some((f, t));
            }
        }
        let Some((f, _)) = best else { return 0 };
        let Ok(v) = vdf::read_text_file(f) else { return 0 };
        let n = v.ci_path(&["Registry", "HKCU", "Software", "Valve", "Steam", "RunningAppID"]).map(|x| x.num()).unwrap_or(0.0);
        as_u32(n).unwrap_or(0)
    }
}

/// GET with up to 3 redirects; the body when the answer is 200.
pub async fn http_get(http: &dyn Http, url: &str, timeout_ms: u64) -> Option<Vec<u8>> {
    let mut url = url.to_string();
    for _ in 0..4 {
        let headers = [("User-Agent", "SteamButtons/1.0".to_string())];
        let res = http.get(&url, &headers, timeout_ms, 12 * 1024 * 1024).await.ok()?;
        if (300..400).contains(&res.status) {
            let loc = res.header("location")?;
            url = url::Url::parse(&url).ok()?.join(loc).ok()?.to_string();
            continue;
        }
        return (res.status == 200).then_some(res.body);
    }
    None
}

thread_local! {
    static ROOT_MEMO: RefCell<HashMap<String, Option<PathBuf>>> = RefCell::new(HashMap::new());
}

/// Name lookup for an app id the user typed in: Steam's local appinfo.vdf first, then (if
/// allowed) the Steam store API.
pub async fn lookup_app(http: &dyn Http, appid: u32, steam_path: &str, online: bool) -> Option<String> {
    let root = ROOT_MEMO.with(|m| m.borrow_mut().entry(steam_path.to_string()).or_insert_with(|| locate_steam(steam_path)).clone());
    let mut name = String::new();
    if let Some(root) = root {
        let info = vdf::read_app_info(&root.join("appcache").join("appinfo.vdf"), &HashSet::from([appid]));
        name = text_of(ci(ci(info.get(&appid), "common"), "name"));
    }
    if name.is_empty() && online {
        let url = format!("https://store.steampowered.com/api/appdetails?appids={appid}&filters=basic");
        if let Some(body) = http_get(http, &url, 6000).await {
            if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                let e = &v[appid.to_string()];
                if crate::js::truthy(e.get("success")) {
                    if let Some(n) = e.get("data").and_then(|d| d.get("name")).filter(|n| crate::js::truthy(Some(n))) {
                        name = crate::js::text(Some(n));
                    }
                }
            }
        }
    }
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Writes `files` (relative path -> contents) under a fresh temporary folder.
    pub fn temp_tree(files: &[(&str, &[u8])]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sb-test-{}", crate::js::random_hex(6)));
        for (rel, data) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shortcuts_vdf(entries: &[(&str, &str, Option<i32>, u32)]) -> Vec<u8> {
        let mut b = vec![0u8];
        b.extend(b"shortcuts\0");
        for (i, (name, exe, appid, last)) in entries.iter().enumerate() {
            b.push(0);
            b.extend(format!("{i}\0").as_bytes());
            if let Some(a) = appid {
                b.push(2);
                b.extend(b"appid\0");
                b.extend(&a.to_le_bytes());
            }
            b.push(1);
            b.extend(b"AppName\0");
            b.extend(name.as_bytes());
            b.push(0);
            b.push(1);
            b.extend(b"Exe\0");
            b.extend(exe.as_bytes());
            b.push(0);
            b.push(2);
            b.extend(b"LastPlayTime\0");
            b.extend(&(*last as i32).to_le_bytes());
            b.push(8);
        }
        b.extend([8, 8]);
        b
    }

    pub fn fake_steam() -> PathBuf {
        let sc = shortcuts_vdf(&[("My Emulator", "\"C:\\emu.exe\"", Some(-1_000_000), 1_700_000_500), ("No Id", "x.exe", None, 0)]);
        temp_tree(&[
            ("config/loginusers.vdf", b"\"users\" { \"76561197960265729\" { \"PersonaName\" \"Me\" \"MostRecent\" \"1\" \"Timestamp\" \"5\" } }"),
            ("steamapps/libraryfolders.vdf", b"\"libraryfolders\" { \"0\" { \"path\" \"/nowhere\" } }"),
            ("steamapps/appmanifest_220.acf", b"\"AppState\" { \"appid\" \"220\" \"name\" \"Half-Life 2\" \"StateFlags\" \"4\" \"LastPlayed\" \"1700000000\" }"),
            ("steamapps/appmanifest_228980.acf", b"\"AppState\" { \"appid\" \"228980\" \"name\" \"Steamworks Common Redistributables\" \"StateFlags\" \"4\" }"),
            ("steamapps/appmanifest_1493710.acf", b"\"AppState\" { \"appid\" \"1493710\" \"name\" \"Proton Experimental\" \"StateFlags\" \"4\" }"),
            ("steamapps/appmanifest_400.acf", b"\"AppState\" { \"appid\" \"400\" \"name\" \"Portal\" \"StateFlags\" \"1026\" }"),
            (
                "userdata/1/config/localconfig.vdf",
                b"\"UserLocalConfigStore\" { \"Software\" { \"Valve\" { \"Steam\" { \"apps\" { \"220\" { \"LastPlayed\" \"1700000100\" } \"10\" { \"LastPlayed\" \"1600000000\" } } } } } }",
            ),
            ("userdata/1/config/shortcuts.vdf", &sc),
        ])
    }

    #[test]
    fn scans_a_steam_folder() {
        let root = fake_steam();
        let r = scan_library(root.to_str().unwrap());
        let keys: Vec<&str> = r.games.iter().map(|g| g.key.as_str()).collect();
        assert!(keys.contains(&"s220"));
        assert!(!keys.contains(&"s228980"));
        assert!(!keys.contains(&"s1493710"));
        let n = r.games.iter().find(|g| g.name == "My Emulator").unwrap();
        assert_eq!(n.appid, (-1_000_000i32) as u32);
        assert_eq!(n.id, shortcut_game_id(n.appid));
        let m = r.games.iter().find(|g| g.name == "No Id").unwrap();
        assert_eq!(m.appid, crc32(b"x.exeNo Id") | 0x80000000);
        assert_eq!(r.meta["user"]["accountId"], "1");
        assert_eq!(r.meta["counts"]["nonSteam"], 2);
        let lp = read_last_played(r.ctx.as_ref().unwrap());
        assert_eq!(lp["s220"], 1700000100.0);
        assert_eq!(lp[&format!("n{}", n.appid)], 1700000500.0);
        assert!(!last_played_signature(r.ctx.as_ref().unwrap()).is_empty());
        let none = scan_library(root.join("missing").to_str().unwrap());
        assert_eq!(none.meta["error"], "not_found_custom");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn helpers() {
        assert_eq!(shortcut_game_id(0x80000001), ((0x80000001u64 << 32) | 0x02000000).to_string());
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
        assert!(excluded_name("Proton 8.0"));
        assert!(excluded_name("Proton-GE"));
        assert!(!excluded_name("Protonmail"));
        assert_eq!(to_uint32(-1.0), 4294967295);
        let mut png = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        png.extend(600u32.to_be_bytes());
        png.extend(900u32.to_be_bytes());
        png.push(0);
        assert_eq!(image_size(&png), Some((600, 900)));
        assert_eq!(classify(Some((600, 900))), Some("portrait"));
        assert_eq!(strip_verbatim(PathBuf::from(r"\\?\C:\Steam")), PathBuf::from(r"C:\Steam"));
    }
}
