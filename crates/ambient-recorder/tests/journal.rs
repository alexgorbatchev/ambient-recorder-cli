use ambient_recorder::{
    journal::{Journal, Level, Record},
    storage::Store,
};
use chrono::{TimeZone, Utc};
use serde_json::json;
use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
};
#[derive(Clone, Default)]
struct Writer(Arc<Mutex<Vec<u8>>>);
impl Write for Writer {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn record(level: Level, msg: &str) -> Record {
    Record::new(chrono::Local.with_ymd_and_hms(2026,10,14,12,0,0).unwrap().with_timezone(&Utc),level,msg,json!({"microphone_name":"USB\u{1b}[2J\nMicrophone","microphone_uid":"native-uid","error":"first\nsecond","playback":"system"})).unwrap()
}
#[test]
fn daily_diagnostics_are_complete_while_console_is_filtered_and_control_safe() {
    for agent in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path()).unwrap());
        let writer = Writer::default();
        let mut journal = Journal::new(store, Some(Box::new(writer.clone())), agent, false);
        for level in [Level::Debug, Level::Info, Level::Warn, Level::Error] {
            journal.event(record(level, "capture\nforged")).unwrap();
        }
        journal
            .event(record(Level::Info, "Microphone available"))
            .unwrap();
        journal.sync().unwrap();
        journal.close().unwrap();
        let console = String::from_utf8(writer.0.lock().unwrap().clone()).unwrap();
        assert_eq!(console.lines().count(), if agent { 4 } else { 3 });
        if agent {
            for line in console.lines() {
                let event: serde_json::Value = serde_json::from_str(line).unwrap();
                assert_eq!(event["microphone_uid"], "native-uid");
                assert!(
                    event["msg"] == "capture\nforged" || event["msg"] == "Microphone available"
                );
            }
        } else {
            assert!(!console.contains('\u{1b}'));
            assert!(console.contains("\\nforged"));
            assert!(console.contains("microphone="));
            assert!(console.contains("all applications"));
            assert!(!console.contains("native-uid"));
        }
        let text = std::fs::read_to_string(dir.path().join("2026/10/14/log.nljson")).unwrap();
        assert_eq!(text.lines().count(), 5);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(text.lines().next().unwrap()).unwrap()["level"],
            "DEBUG"
        );
    }
}
#[test]
fn interrupted_log_tail_is_preserved_exactly_or_safely_rejected() {
    use base64::Engine;
    for partial in [
        b"{\"msg\":\"valid\"}".to_vec(),
        b"partial\xff".to_vec(),
        vec![b'x'; 65_537],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let day = dir.path().join("2026/10/14");
        std::fs::create_dir_all(&day).unwrap();
        let path = day.join("log.nljson");
        std::fs::write(&path, &partial).unwrap();
        let writer = Writer::default();
        let mut journal = Journal::new(
            Arc::new(Store::open(dir.path()).unwrap()),
            Some(Box::new(writer.clone())),
            true,
            false,
        );
        let result = journal.event(record(Level::Warn, "next"));
        journal.close().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        if partial.len() > 65_536 {
            assert!(result.is_err());
            assert_eq!(bytes, partial);
            let out = String::from_utf8(writer.0.lock().unwrap().clone()).unwrap();
            assert!(out.contains("log_error"));
        } else {
            result.unwrap();
            let lines: Vec<serde_json::Value> = bytes
                .split(|b| *b == b'\n')
                .filter(|b| !b.is_empty())
                .map(|b| serde_json::from_slice(b).unwrap())
                .collect();
            if partial[0] == b'{' {
                assert_eq!(lines[0]["msg"], "valid");
            } else {
                assert_eq!(
                    base64::engine::general_purpose::STANDARD
                        .decode(lines[0]["partial_tail_base64"].as_str().unwrap())
                        .unwrap(),
                    partial
                );
            }
            assert_eq!(lines.last().unwrap()["msg"], "next");
        }
    }
}

#[test]
fn log_recovery_preserves_complete_prefix_and_utf8_partial_tail() {
    for partial in ["", "unfinished diagnostic é"] {
        let dir = tempfile::tempdir().unwrap();
        let day = dir.path().join("2026/10/14");
        std::fs::create_dir_all(&day).unwrap();
        let path = day.join("log.nljson");
        let prefix = "{\"msg\":\"complete\"}\n";
        std::fs::write(&path, format!("{prefix}{partial}")).unwrap();
        let mut journal = Journal::new(
            Arc::new(Store::open(dir.path()).unwrap()),
            None,
            false,
            false,
        );
        journal.event(record(Level::Info, "next")).unwrap();
        journal.close().unwrap();
        let output = std::fs::read_to_string(&path).unwrap();
        assert!(output.starts_with(prefix));
        let lines: Vec<serde_json::Value> = output
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), if partial.is_empty() { 2 } else { 3 });
        if !partial.is_empty() {
            assert_eq!(lines[1]["partial_tail"], partial);
            assert_eq!(lines[1]["level"], "WARN");
        }
        assert_eq!(lines.last().unwrap()["msg"], "next");
    }
}

#[test]
fn invalid_fields_are_rejected_and_colored_failure_diagnostics_preserve_control_bytes() {
    for fields in [
        json!([]),
        json!({"time": "forged"}),
        json!({"level": "forged"}),
        json!({"msg": "forged"}),
    ] {
        assert!(Record::now(Level::Info, "actual", fields).is_err());
    }
    for (level, tag) in [
        (Level::Debug, "DBG"),
        (Level::Info, "INF"),
        (Level::Warn, "WRN"),
        (Level::Error, "ERR"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path()).unwrap());
        // A file blocks creation of the daily directory, exercising the actual
        // persistence error while the console remains available.
        std::fs::write(dir.path().join("2026"), "preserved").unwrap();
        let writer = Writer::default();
        let mut journal = Journal::new(store, Some(Box::new(writer.clone())), false, true);
        assert!(journal.event(record(level, "failure\nforged")).is_err());
        journal.close().unwrap();
        let output = String::from_utf8(writer.0.lock().unwrap().clone()).unwrap();
        assert_eq!(output.lines().count(), 1);
        assert!(output.contains(tag));
        assert!(output.contains("\u{1b}["));
        assert!(output.contains("failure\\nforged"));
        assert!(!output.contains("\u{1b}[2J"));
        assert!(output.contains("log_error="));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("2026")).unwrap(),
            "preserved"
        );
    }
}

fn lines(fields: serde_json::Value, agent: bool) -> (String, String) {
    let dir = tempfile::tempdir().unwrap();
    let writer = Writer::default();
    let mut journal = Journal::new(
        Arc::new(Store::open(dir.path()).unwrap()),
        Some(Box::new(writer.clone())),
        agent,
        false,
    );
    let at = chrono::Local
        .with_ymd_and_hms(2026, 10, 14, 12, 0, 0)
        .unwrap()
        + chrono::Duration::milliseconds(250);
    let record = Record::new(at.with_timezone(&Utc), Level::Warn, "Event", fields).unwrap();
    journal.event(record).unwrap();
    journal.close().unwrap();
    let console = String::from_utf8(writer.0.lock().unwrap().clone()).unwrap();
    let daily = std::fs::read_to_string(dir.path().join("2026/10/14/log.nljson")).unwrap();
    (console, daily)
}

#[test]
fn console_text_folds_home_paths_while_daily_records_stay_absolute_and_ordered() {
    let home = std::env::var("HOME").unwrap();
    let fields = json!({
        "path": format!("{home}/audio/x.opus"),
        "source": "mic-1",
        "acquired_at": "unchanged",
        "error": format!("open {home}/audio: failed"),
        "microphone_id": 7,
        "dropped_frames": 12,
        "log_error": null,
        "clock_shift": "",
    });
    let offset = chrono::Local
        .with_ymd_and_hms(2026, 10, 14, 12, 0, 0)
        .unwrap()
        .format("%:z")
        .to_string();
    let suffix = if offset == "+00:00" {
        "Z".into()
    } else {
        offset.clone()
    };
    let (console, daily) = lines(fields.clone(), false);
    assert_eq!(
        console,
        format!(
            "2026-10-14 12:00:00.250 {} WRN Event file=~/audio/x.opus source=mic-1 error=\"open ~/audio: failed\" dropped_frames=12\n",
            offset.replace(':', "")
        )
    );
    let record = |home: &str| {
        format!(
            r#"{{"time":"2026-10-14T12:00:00.25{suffix}","level":"WARN","msg":"Event","path":"{home}/audio/x.opus","source":"mic-1","acquired_at":"unchanged","error":"open {home}/audio: failed","microphone_id":7,"dropped_frames":12,"log_error":null,"clock_shift":""}}"#
        ) + "\n"
    };
    assert_eq!(daily, record(&home));
    let (console, daily) = lines(fields, true);
    assert_eq!(console, record("~"));
    assert_eq!(daily, record(&home));
}

#[test]
fn console_values_are_quoted_only_when_they_would_be_ambiguous() {
    for (value, shown) in [
        ("plain", "plain"),
        ("a'b\\c", "a'b\\c"),
        ("é’", "é’"),
        ("two words", "\"two words\""),
        ("a=b", "\"a=b\""),
        ("say \"hi\"", "\"say \\\"hi\\\"\""),
        ("no\u{a0}break", "\"no\\u00a0break\""),
    ] {
        let (console, _) = lines(json!({ "source": value }), false);
        assert!(
            console.ends_with(&format!(" source={shown}\n")),
            "{console}"
        );
    }
}
