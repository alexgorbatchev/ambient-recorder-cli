//! Text formats shared by diagnostics and command output. Folding is for output
//! only: filesystem calls, subprocess arguments and written files keep absolute paths.
use chrono::{DateTime, TimeZone};
use std::{path::Path, path::PathBuf, sync::LazyLock, time::Duration};

/// The home directory from `HOME`, or an empty path when it is unset.
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").unwrap_or_default().into()
}

/// The cleaned home directory, or `None` when it is unknown, relative, or the
/// filesystem root, where folding would rewrite every path.
fn foldable(home: &Path) -> Option<String> {
    if !home.is_absolute() {
        return None;
    }
    let home: PathBuf = home.components().collect();
    let home = home.to_str()?;
    (home != "/").then(|| home.to_owned())
}

/// Show a leading home directory as `~`, matching whole path segments only.
pub fn fold(path: &str, home: &Path) -> String {
    let Some(home) = foldable(home) else {
        return path.into();
    };
    match path.strip_prefix(&home) {
        Some("") => "~".into(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.into(),
    }
}

/// Apply [`fold`] to each newline-separated path.
pub fn fold_lines(paths: &str, home: &Path) -> String {
    paths
        .split('\n')
        .map(|path| fold(path, home))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Fold every absolute path embedded in text. An occurrence of the home directory
/// is folded only where it starts a path and ends at a segment boundary.
pub fn fold_text(text: &str, home: &Path) -> String {
    let Some(home) = foldable(home) else {
        return text.into();
    };
    let continues = |c: char| matches!(c, '/' | '.' | '-' | '_' | '~') || c.is_alphanumeric();
    let mut output = String::with_capacity(text.len());
    let mut position = 0;
    for (start, _) in text.match_indices(&home) {
        let end = start + home.len();
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        output.push_str(&text[position..start]);
        if before.is_none_or(|c| !continues(c)) && after.is_none_or(|c| c == '/' || !continues(c)) {
            output.push('~');
        } else {
            output.push_str(&home);
        }
        position = end;
    }
    output.push_str(&text[position..]);
    output
}

/// Whether a character displays as itself: letters, marks, numbers, punctuation,
/// symbols and the ASCII space.
pub(crate) fn printable(c: char) -> bool {
    static PRINTABLE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\A[\p{L}\p{M}\p{N}\p{P}\p{S} ]\z").expect("printable character class")
    });
    match c {
        ' '..='~' => true,
        c if c.is_ascii() => false,
        c => PRINTABLE.is_match(c.encode_utf8(&mut [0; 4])),
    }
}

/// Quote a value for single-line output, escaping quotes, backslashes and
/// characters that are not printable.
pub fn quote(text: &str) -> String {
    let mut output = String::with_capacity(text.len() + 2);
    output.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => output.extend(['\\', c]),
            '\x07' => output.push_str("\\a"),
            '\x08' => output.push_str("\\b"),
            '\x0c' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\x0b' => output.push_str("\\v"),
            c if printable(c) => output.push(c),
            c if c < ' ' || c == '\x7f' => output.push_str(&format!("\\x{:02x}", u32::from(c))),
            c if u32::from(c) < 0x1_0000 => output.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => output.push_str(&format!("\\U{:08x}", u32::from(c))),
        }
    }
    output.push('"');
    output
}

/// Format nanoseconds with the units configuration accepts, such as `1m30s`,
/// `250ms` or `-1.5s`.
pub fn nanoseconds(nanos: i128) -> String {
    let sign = if nanos < 0 { "-" } else { "" };
    let nanos = nanos.unsigned_abs();
    let fraction = |value: u128, unit: u128| {
        let whole = value / unit;
        let rest = value % unit;
        if rest == 0 {
            return whole.to_string();
        }
        let width = unit.ilog10() as usize;
        let digits = format!("{rest:0width$}");
        format!("{whole}.{}", digits.trim_end_matches('0'))
    };
    let text = match nanos {
        0 => "0s".into(),
        1..1_000 => format!("{nanos}ns"),
        1_000..1_000_000 => format!("{}µs", fraction(nanos, 1_000)),
        1_000_000..1_000_000_000 => format!("{}ms", fraction(nanos, 1_000_000)),
        _ => {
            let minutes = nanos / 60_000_000_000;
            let seconds = fraction(nanos % 60_000_000_000, 1_000_000_000);
            match (minutes / 60, minutes % 60) {
                (0, 0) => format!("{seconds}s"),
                (0, minutes) => format!("{minutes}m{seconds}s"),
                (hours, minutes) => format!("{hours}h{minutes}m{seconds}s"),
            }
        }
    };
    format!("{sign}{text}")
}

pub fn duration(value: Duration) -> String {
    nanoseconds(value.as_nanos() as i128)
}

/// RFC 3339 with trailing zeros removed from the fractional seconds and `Z` for UTC.
pub fn timestamp<Tz: TimeZone>(at: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let nanos = at.format("%9f").to_string();
    let fraction = nanos.trim_end_matches('0');
    let fraction = if fraction.is_empty() {
        String::new()
    } else {
        format!(".{fraction}")
    };
    let offset = at.format("%:z").to_string();
    let offset = if offset == "+00:00" { "Z" } else { &offset };
    format!("{}{fraction}{offset}", at.format("%Y-%m-%dT%H:%M:%S"))
}
