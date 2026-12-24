//! Names and numbers, made safe and short enough to print.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const GB: f64 = (1u64 << 30) as f64;

/// A name that is safe to print. File names can hold terminal commands, line breaks and
/// characters that reverse the text around them.
pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{200b}'..='\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{2060}' | '\u{feff}' | '\u{ad}'))
        .map(|c| if c.is_control() || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2061}'..='\u{206f}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}') { '\u{fffd}' } else { c })
        .collect()
}

/// Columns a character takes: 2 for Chinese, Japanese, Korean and emoji, 0 for accents that sit on another.
pub fn columns(c: char) -> usize {
    c.width().unwrap_or(0)
}

pub fn span(s: &str) -> usize {
    s.width()
}

pub fn clip(s: &str, max: usize) -> String {
    if span(s) <= max {
        return s.into();
    }
    let (mut out, mut used) = (String::new(), 0);
    for c in s.chars() {
        if used + columns(c) + 1 > max {
            break;
        }
        used += columns(c);
        out.push(c);
    }
    if max > 0 {
        out.push('…');
    }
    out
}

pub fn gb(bytes: u64) -> String {
    match bytes as f64 / GB {
        g if g >= 0.05 => format!("{g:.1} GB"),
        g => format!("{:.0} MB", g * 1024.0),
    }
}

/// The home folder's real path, the way a scan sees it.
pub fn home() -> String {
    static HOME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        let home = std::env::var("HOME").ok().filter(|h| h.starts_with('/')).unwrap_or_else(|| "/var/empty".into());
        let real = std::fs::canonicalize(&home).map_or(home, |p| p.to_string_lossy().into_owned());
        real.strip_prefix(crate::disk::DATA).filter(|r| r.starts_with('/')).unwrap_or(&real).trim_end_matches('/').into()
    })
    .clone()
}

/// A path with the home folder as "~", safe to print.
pub fn short(path: &str) -> String {
    let home = home();
    match path.strip_prefix(&home) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => clean(&format!("~{rest}")),
        _ => clean(path),
    }
}

pub fn base(path: &str) -> &str {
    path.rsplit('/').next().filter(|b| !b.is_empty()).unwrap_or(path)
}

pub fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(i) => &path[..i],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_and_fit() {
        assert_eq!(clean("a\x1b]0;x\x07b\nc\u{202e}d"), "a\u{fffd}]0;x\u{fffd}b\u{fffd}c\u{fffd}d");
        assert_eq!(clip("漢字漢字", 5), "漢字…");
        assert_eq!(span(&clip("🎉🎉🎉 party", 6)), 5);
        assert_eq!(clip("abc", 0), "");
        assert_eq!((base("/a/b"), base("/"), parent("/a"), parent("/a/b")), ("b", "/", "/", "/a"));
    }
}
