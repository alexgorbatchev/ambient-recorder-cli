use ambient_recorder::display::{
    duration, fold, fold_lines, fold_text, nanoseconds, quote, timestamp,
};
use chrono::{TimeZone, Timelike};
use std::{path::Path, time::Duration};

#[test]
fn home_paths_fold_only_at_whole_segments() {
    let home = Path::new("/Users/dev/");
    assert_eq!(fold("/Users/dev", home), "~");
    assert_eq!(fold("/Users/dev/audio", home), "~/audio");
    assert_eq!(
        fold("/Users/developer/audio", home),
        "/Users/developer/audio"
    );
    assert_eq!(fold("audio", home), "audio");
    assert_eq!(
        fold_lines("/Users/dev/a\n/other/b\n/Users/dev", home),
        "~/a\n/other/b\n~"
    );
    for (text, folded) in [
        ("open /Users/dev/a: missing", "open ~/a: missing"),
        ("{/Users/dev},</Users/dev/b>", "{~},<~/b>"),
        ("/Users/dev/Users/dev", "~/Users/dev"),
        ("/Users/dev/Users/dev/x", "~/Users/dev/x"),
        ("/mnt/Users/dev/a", "/mnt/Users/dev/a"),
        (
            "/Users/dev-old/a /Users/dev.old",
            "/Users/dev-old/a /Users/dev.old",
        ),
        ("x/Users/dev/a", "x/Users/dev/a"),
        ("no path", "no path"),
    ] {
        assert_eq!(fold_text(text, home), folded, "{text}");
    }
    for home in ["", "relative", "/"] {
        assert_eq!(fold("/Users/dev/a", Path::new(home)), "/Users/dev/a");
        assert_eq!(fold_text("/Users/dev/a", Path::new(home)), "/Users/dev/a");
    }
}

#[test]
fn quoted_values_stay_on_one_line_and_keep_printable_text() {
    assert_eq!(quote("Alex’s \"Mic\" é 'x'"), r#""Alex’s \"Mic\" é 'x'""#);
    assert_eq!(quote("e\u{301}"), "\"e\u{301}\"");
    assert_eq!(
        quote("a\\b\n\r\t\x07\x08\x0b\x0c\x01\x7f\u{a0}\u{2028}\u{e0001}"),
        r#""a\\b\n\r\t\a\b\v\f\x01\x7f\u00a0\u2028\U000e0001""#
    );
}

#[test]
fn durations_and_timestamps_use_diagnostic_formats() {
    for (nanos, text) in [
        (0, "0s"),
        (1, "1ns"),
        (1_500, "1.5µs"),
        (250_000_000, "250ms"),
        (1_000_000_001, "1.000000001s"),
        (90_000_000_000, "1m30s"),
        (3_600_000_000_000, "1h0m0s"),
        (-1_500_000_000, "-1.5s"),
    ] {
        assert_eq!(nanoseconds(nanos), text);
    }
    assert_eq!(duration(Duration::from_secs(30)), "30s");
    let utc = chrono::Utc
        .with_ymd_and_hms(2026, 11, 30, 1, 2, 3)
        .unwrap()
        .with_nanosecond(120_000_000)
        .unwrap();
    assert_eq!(timestamp(&utc), "2026-11-30T01:02:03.12Z");
    let east = utc.with_timezone(&chrono::FixedOffset::west_opt(5 * 3600).unwrap());
    assert_eq!(
        timestamp(&east.with_nanosecond(0).unwrap()),
        "2026-11-29T20:02:03-05:00"
    );
}
