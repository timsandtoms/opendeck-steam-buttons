//! steam:// URL helpers: the parts of `shared/url-tools.js` the plugin itself needs.
//! (The inspector keeps using the JavaScript file.)

use crate::js::encode_uri_component;

/// A game as the inspector and the URL helpers see it.
pub struct GameRef<'a> {
    pub kind: &'a str,
    pub id: &'a str,
}

/// A fresh URL for a library entry: run / launch / dialog (non-Steam shortcuts always rungameid).
pub fn for_game(game: &GameRef, method: &str) -> String {
    if game.kind == "nonsteam" {
        return format!("steam://rungameid/{}", game.id);
    }
    match method {
        "dialog" => format!("steam://launch/{}/dialog", game.id),
        "launch" => format!("steam://launch/{}", game.id),
        _ => format!("steam://run/{}", game.id),
    }
}

fn is_js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// Makes a URL safe to hand to the operating system. Only steam:// is allowed.
/// Returns None when the URL must not be opened.
pub fn normalize_for_open(url: &str) -> Option<String> {
    let s = url.trim_matches(is_js_space);
    if !crate::js::starts_with_ci(s, "steam://") {
        return None;
    }
    let next = s["steam://".len()..].chars().next()?;
    if next != ' ' && is_js_space(next) {
        return None;
    }
    if s.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f) {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        let code = ch as u32;
        if !(0x21..=0x7e).contains(&code) || "\"<>\\^`{|}".contains(ch) {
            out.push_str(&encode_uri_component(&ch.to_string()));
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_for_games() {
        let g = GameRef { kind: "steam", id: "220" };
        assert_eq!(for_game(&g, "run"), "steam://run/220");
        assert_eq!(for_game(&g, "launch"), "steam://launch/220");
        assert_eq!(for_game(&g, "dialog"), "steam://launch/220/dialog");
        let n = GameRef { kind: "nonsteam", id: "123" };
        assert_eq!(for_game(&n, "dialog"), "steam://rungameid/123");
    }

    #[test]
    fn only_steam_urls_are_opened() {
        assert_eq!(normalize_for_open(" steam://run/220 ").as_deref(), Some("steam://run/220"));
        assert_eq!(normalize_for_open("STEAM://run/220").as_deref(), Some("STEAM://run/220"));
        assert_eq!(normalize_for_open("steam://run/1//-a b|c/").as_deref(), Some("steam://run/1//-a%20b%7Cc/"));
        assert_eq!(normalize_for_open("steam://run/é").as_deref(), Some("steam://run/%C3%A9"));
        assert_eq!(normalize_for_open("http://example.com"), None);
        assert_eq!(normalize_for_open("steam://"), None);
        assert_eq!(normalize_for_open("steam://run/1\n"), Some("steam://run/1".into()));
        assert_eq!(normalize_for_open("steam://run/1\u{7}x"), None);
    }
}
