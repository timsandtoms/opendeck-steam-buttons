//! Minimal readers for the Valve formats Steam Buttons needs:
//!   - text KeyValues   (libraryfolders.vdf, appmanifest_*.acf, localconfig.vdf, loginusers.vdf)
//!   - binary KeyValues (shortcuts.vdf)
//!   - appinfo.vdf      (v40 / v41, only the entries that are asked for)

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// One KeyValues value: text, a number (binary files only) or a nested block.
#[derive(Debug, Clone, PartialEq)]
pub enum Kv {
    Str(String),
    Num(f64),
    Obj(Vec<(String, Kv)>),
}

impl Kv {
    /// Case-insensitive lookup (an exact match wins).
    pub fn ci(&self, key: &str) -> Option<&Kv> {
        let Kv::Obj(items) = self else { return None };
        if let Some((_, v)) = items.iter().find(|(k, _)| k == key) {
            return Some(v);
        }
        items.iter().find(|(k, _)| k.eq_ignore_ascii_case(key) || k.to_lowercase() == key.to_lowercase()).map(|(_, v)| v)
    }

    /// Case-insensitive path lookup: `ci_path(&["a", "b", "c"])`.
    pub fn ci_path(&self, keys: &[&str]) -> Option<&Kv> {
        let mut cur = self;
        for k in keys {
            cur = cur.ci(k)?;
        }
        Some(cur)
    }

    pub fn entries(&self) -> &[(String, Kv)] {
        match self {
            Kv::Obj(items) => items,
            _ => &[],
        }
    }

    pub fn is_obj(&self) -> bool {
        matches!(self, Kv::Obj(_))
    }

    /// JavaScript truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Kv::Str(s) => !s.is_empty(),
            Kv::Num(n) => *n != 0.0 && !n.is_nan(),
            Kv::Obj(_) => true,
        }
    }

    /// The value as text, like `String(v)` (blocks give "").
    pub fn text(&self) -> String {
        match self {
            Kv::Str(s) => s.clone(),
            Kv::Num(n) => crate::js::num_text(*n),
            Kv::Obj(_) => String::new(),
        }
    }

    /// `Number(v)`.
    pub fn num(&self) -> f64 {
        match self {
            Kv::Str(s) => crate::js::str_number(s),
            Kv::Num(n) => *n,
            Kv::Obj(_) => f64::NAN,
        }
    }
}

/// `ci(obj, key)` that tolerates a missing object.
pub fn ci<'a>(v: Option<&'a Kv>, key: &str) -> Option<&'a Kv> {
    v.and_then(|v| v.ci(key))
}

/// `v || ''` as text.
pub fn text_of(v: Option<&Kv>) -> String {
    match v {
        Some(v) if v.truthy() => v.text(),
        _ => String::new(),
    }
}

/// `Number(v || 0)`.
pub fn num_of(v: Option<&Kv>) -> f64 {
    match v {
        Some(v) if v.truthy() => v.num(),
        _ => 0.0,
    }
}

fn set(items: &mut Vec<(String, Kv)>, key: String, value: Kv) {
    if let Some(slot) = items.iter_mut().find(|(k, _)| *k == key) {
        slot.1 = value;
    } else {
        items.push((key, value));
    }
}

// ---------------------------------------------------------------- text VDF

enum Tok {
    S(String),
    Open,
    Close,
}

struct TextParser<'a> {
    c: Vec<char>,
    i: usize,
    _src: std::marker::PhantomData<&'a ()>,
}

fn is_js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

impl TextParser<'_> {
    fn skip(&mut self) {
        let n = self.c.len();
        while self.i < n {
            let c = self.c[self.i];
            if c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\u{feff}' {
                self.i += 1;
            } else if c == '/' && self.c.get(self.i + 1) == Some(&'/') {
                while self.i < n && self.c[self.i] != '\n' {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
    }

    fn quoted(&mut self) -> String {
        let n = self.c.len();
        let mut j = self.i + 1;
        let mut out = String::new();
        while j < n {
            let c = self.c[j];
            if c == '\\' {
                match self.c.get(j + 1) {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(*other),
                    None => {}
                }
                j += 2;
            } else if c == '"' {
                self.i = j + 1;
                return out;
            } else {
                out.push(c);
                j += 1;
            }
        }
        self.i = n;
        out
    }

    fn token(&mut self) -> Option<Tok> {
        self.skip();
        let ch = *self.c.get(self.i)?;
        match ch {
            '"' => Some(Tok::S(self.quoted())),
            '{' => {
                self.i += 1;
                Some(Tok::Open)
            }
            '}' => {
                self.i += 1;
                Some(Tok::Close)
            }
            _ => {
                let start = self.i;
                while self.i < self.c.len() {
                    let c = self.c[self.i];
                    if is_js_space(c) || c == '{' || c == '}' || c == '"' {
                        break;
                    }
                    self.i += 1;
                }
                Some(Tok::S(self.c[start..self.i].iter().collect()))
            }
        }
    }

    fn object(&mut self, depth: usize) -> Kv {
        let mut items = Vec::new();
        loop {
            let k = match self.token() {
                None | Some(Tok::Close) => return Kv::Obj(items),
                Some(Tok::Open) => continue,
                Some(Tok::S(s)) => s,
            };
            match self.token() {
                None => return Kv::Obj(items),
                Some(Tok::Open) => {
                    // Deeply nested junk: read it flat rather than overflowing the stack.
                    let v = if depth < 200 { self.object(depth + 1) } else { Kv::Obj(Vec::new()) };
                    set(&mut items, k, v);
                }
                Some(Tok::Close) => return Kv::Obj(items),
                Some(Tok::S(v)) => set(&mut items, k, Kv::Str(v)),
            }
        }
    }
}

/// Parses text KeyValues.
pub fn parse_text(text: &str) -> Kv {
    let mut p = TextParser { c: text.chars().collect(), i: 0, _src: std::marker::PhantomData };
    p.object(0)
}

/// Reads and parses a text KeyValues file.
pub fn read_text_file(file: &Path) -> std::io::Result<Kv> {
    let bytes = std::fs::read(file)?;
    Ok(parse_text(&String::from_utf8_lossy(&bytes)))
}

// -------------------------------------------------------------- binary VDF

/// A damaged binary file (the message says where).
#[derive(Debug)]
#[allow(dead_code)]
pub struct VdfError(pub String);

fn err<T>(msg: &str) -> Result<T, VdfError> {
    Err(VdfError(msg.to_string()))
}

fn read_cstring(buf: &[u8], pos: usize) -> (String, usize) {
    let start = pos.min(buf.len());
    let end = buf[start..].iter().position(|&b| b == 0).map(|i| start + i).unwrap_or(buf.len());
    (String::from_utf8_lossy(&buf[start..end]).into_owned(), end + 1)
}

fn rd<const N: usize>(buf: &[u8], pos: usize) -> Result<[u8; N], VdfError> {
    buf.get(pos..pos + N).map(|s| s.try_into().unwrap()).ok_or(VdfError("read past the end".into()))
}

/// Parses a binary KeyValues block starting at `pos`. `strings` (optional) is the appinfo v41
/// string table; keys are then indices into it. Returns the block and where it ended.
pub fn parse_binary(buf: &[u8], pos: usize, strings: Option<&[String]>) -> Result<(Kv, usize), VdfError> {
    let mut pos = pos;
    let v = read_object(buf, &mut pos, strings, 0)?;
    Ok((v, pos))
}

fn read_object(buf: &[u8], pos: &mut usize, strings: Option<&[String]>, depth: usize) -> Result<Kv, VdfError> {
    if depth > 64 {
        return err("binary vdf nested too deeply");
    }
    let mut items = Vec::new();
    while *pos < buf.len() {
        let ty = buf[*pos];
        *pos += 1;
        if ty == 8 {
            break;
        }
        let key = match strings {
            Some(table) => {
                let idx = u32::from_le_bytes(rd::<4>(buf, *pos)?) as usize;
                *pos += 4;
                table.get(idx).cloned().unwrap_or_else(|| idx.to_string())
            }
            None => {
                let (s, p) = read_cstring(buf, *pos);
                *pos = p;
                s
            }
        };
        let value = match ty {
            0 => read_object(buf, pos, strings, depth + 1)?,
            1 => {
                let (s, p) = read_cstring(buf, *pos);
                *pos = p;
                Kv::Str(s)
            }
            2 => {
                let v = i32::from_le_bytes(rd::<4>(buf, *pos)?);
                *pos += 4;
                Kv::Num(v as f64)
            }
            3 => {
                let v = f32::from_le_bytes(rd::<4>(buf, *pos)?);
                *pos += 4;
                Kv::Num(v as f64)
            }
            4 | 6 => {
                let v = u32::from_le_bytes(rd::<4>(buf, *pos)?);
                *pos += 4;
                Kv::Num(v as f64)
            }
            5 => {
                let mut end = *pos;
                while end + 1 < buf.len() && (buf[end] != 0 || buf[end + 1] != 0) {
                    end += 2;
                }
                let units: Vec<u16> = buf[(*pos).min(buf.len())..end.min(buf.len())]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                *pos = end + 2;
                Kv::Str(String::from_utf16_lossy(&units))
            }
            7 => {
                let v = u64::from_le_bytes(rd::<8>(buf, *pos)?);
                *pos += 8;
                Kv::Str(v.to_string())
            }
            10 => {
                let v = i64::from_le_bytes(rd::<8>(buf, *pos)?);
                *pos += 8;
                Kv::Str(v.to_string())
            }
            other => return Err(VdfError(format!("unknown binary vdf type {other} at {}", *pos - 1))),
        };
        set(&mut items, key, value);
    }
    Ok(Kv::Obj(items))
}

// ------------------------------------------------------------- appinfo.vdf

/// Small windowed reader so scanning 100k+ entries doesn't mean 100k reads.
struct FileWindow {
    file: File,
    size: u64,
    start: u64,
    buf: Vec<u8>,
}

impl FileWindow {
    fn read(&mut self, pos: u64, len: usize) -> &[u8] {
        let len = if pos + len as u64 > self.size { self.size.saturating_sub(pos) as usize } else { len };
        if pos >= self.start && pos + len as u64 <= self.start + self.buf.len() as u64 {
            let at = (pos - self.start) as usize;
            return &self.buf[at..at + len];
        }
        let want = (self.size - pos.min(self.size)).min(len.max(4 * 1024 * 1024) as u64) as usize;
        let mut b = vec![0u8; want];
        let mut got = 0;
        if self.file.seek(SeekFrom::Start(pos)).is_ok() {
            while got < want {
                match self.file.read(&mut b[got..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got += n,
                }
            }
        }
        b.truncate(got);
        self.buf = b;
        self.start = pos;
        &self.buf[..len.min(got)]
    }
}

const APPINFO_V40: u32 = 0x07564428;
const APPINFO_V41: u32 = 0x07564429;

/// Reads selected entries out of appinfo.vdf: appid -> its "appinfo" block.
pub fn read_app_info(file: &Path, wanted: &HashSet<u32>) -> HashMap<u32, Kv> {
    let mut result = HashMap::new();
    if wanted.is_empty() {
        return result;
    }
    let _ = (|| -> Option<()> {
        let f = File::open(file).ok()?;
        let size = f.metadata().ok()?.len();
        let mut win = FileWindow { file: f, size, start: 0, buf: Vec::new() };
        let head = win.read(0, 16).to_vec();
        if head.len() < 8 {
            return None;
        }
        let magic = u32::from_le_bytes(head[0..4].try_into().ok()?);
        let mut pos: u64;
        let mut strings: Option<Vec<String>> = None;
        let mut limit = size;
        if magic == APPINFO_V41 {
            if head.len() < 16 {
                return None;
            }
            pos = 16;
            let table_offset = i64::from_le_bytes(head[8..16].try_into().ok()?);
            if !(table_offset > 16 && (table_offset as u64) < size) {
                return None;
            }
            limit = table_offset as u64;
            let mut tb = Vec::new();
            let mut tf = File::open(file).ok()?;
            tf.seek(SeekFrom::Start(table_offset as u64)).ok()?;
            tf.read_to_end(&mut tb).ok()?;
            let count = u32::from_le_bytes(tb.get(0..4)?.try_into().ok()?) as usize;
            let mut table = Vec::with_capacity(count.min(1 << 20));
            let mut p = 4;
            while table.len() < count && p < tb.len() {
                let (s, np) = read_cstring(&tb, p);
                table.push(s);
                p = np;
            }
            strings = Some(table);
        } else if magic == APPINFO_V40 {
            pos = 8;
        } else {
            return None; // unknown or older format
        }

        let mut remaining = wanted.len();
        while pos + 8 <= limit && remaining > 0 {
            let h = win.read(pos, 8);
            if h.len() < 8 {
                break;
            }
            let appid = u32::from_le_bytes(h[0..4].try_into().ok()?);
            let entry_size = u32::from_le_bytes(h[4..8].try_into().ok()?) as u64;
            if appid == 0 || entry_size < 60 {
                break;
            }
            if wanted.contains(&appid) {
                let entry = win.read(pos + 8, entry_size as usize);
                if entry.len() as u64 == entry_size {
                    if let Ok((kv, _)) = parse_binary(entry, 60, strings.as_deref()) {
                        let v = kv.ci("appinfo").filter(|v| v.truthy()).cloned().unwrap_or(kv);
                        result.insert(appid, v);
                    }
                }
                remaining -= 1;
            }
            pos += 8 + entry_size;
        }
        Some(())
    })();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_keyvalues() {
        let v = parse_text(
            "\"Root\"\n{\n  // comment\n  \"A\"  \"1\"\n  \"b\" { \"x\" \"q\\\"uote\\n\" }\n  bare value\n  \"A\" \"2\"\n}\n",
        );
        let root = v.ci("root").unwrap();
        assert_eq!(root.ci("a").unwrap().text(), "2");
        assert_eq!(root.ci_path(&["B", "X"]).unwrap().text(), "q\"uote\n");
        assert_eq!(root.ci("bare").unwrap().text(), "value");
        assert_eq!(root.entries()[0].0, "A");
    }

    #[test]
    fn binary_keyvalues() {
        let mut b = vec![0u8];
        b.extend(b"shortcuts\0");
        b.push(0);
        b.extend(b"0\0");
        b.push(2);
        b.extend(b"appid\0");
        b.extend(&(-5i32).to_le_bytes());
        b.push(1);
        b.extend(b"AppName\0Game\0");
        b.push(7);
        b.extend(b"big\0");
        b.extend(&u64::MAX.to_le_bytes());
        b.extend([8, 8, 8]);
        let (v, _) = parse_binary(&b, 0, None).unwrap();
        let e = v.ci_path(&["shortcuts", "0"]).unwrap();
        assert_eq!(e.ci("APPID").unwrap().num(), -5.0);
        assert_eq!(e.ci("appname").unwrap().text(), "Game");
        assert_eq!(e.ci("big").unwrap().text(), u64::MAX.to_string());
        assert!(parse_binary(&[2, b'k', 0, 1], 0, None).is_err());
    }
}
