use ambient_recorder::{
    Error,
    storage::{Segment, Store, current_files},
};
use chrono::{DateTime, TimeZone, Utc};
use std::{
    fs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};

fn at(hour: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 10, 14, hour, 30, 0).unwrap()
}
fn sources(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}
fn reserve(store: &Store, at: DateTime<Utc>) -> Vec<Segment> {
    store
        .create_segments(at, &sources(&["mic-1", "playback"]))
        .unwrap()
        .files
}
fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn snapshots_list_only_segments_the_recorder_still_locks() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("audio");
    assert!(matches!(current_files(&output), Err(Error::NoCurrentFiles)));
    assert!(!output.exists());
    let store = Store::open(&output).unwrap();
    let lock = store.lock().unwrap();
    let error = Store::open(&output).unwrap().lock().unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("lock recording directory (another recorder may be active): ")
    );
    let mut segments = reserve(&store, at(12));
    segments[0].file.write_all(b"OggS").unwrap();
    store
        .mark_current(&segments.iter().collect::<Vec<_>>())
        .unwrap();
    let paths: Vec<_> = segments.iter().map(|s| output.join(&s.relative)).collect();
    for _ in 0..32 {
        assert_eq!(current_files(&output).unwrap(), paths);
    }
    // The on-disk snapshot is a JSON array of relative paths.
    assert_eq!(
        fs::read_to_string(output.join(".recording.current")).unwrap(),
        r#"["2026/10/14/12-30-00.000000000-mic-1.opus","2026/10/14/12-30-00.000000000-playback.opus"]"#
    );
    assert_eq!(mode(&output.join(".recording.current")), 0o600);
    assert_eq!(mode(&paths[0]), 0o600);
    assert_eq!(mode(&output.join("2026/10/14")), 0o700);
    // Publishing again replaces the snapshot while the locks stay held.
    let added = store.create_segment(&at(12), "mic-2").unwrap();
    store
        .mark_current(&[&segments[0], &added, &segments[1]])
        .unwrap();
    assert_eq!(current_files(&output).unwrap().len(), 3);
    // A crash releases locks without removing the snapshot.
    drop(added);
    assert_eq!(current_files(&output).unwrap(), paths);
    drop(segments);
    assert!(matches!(current_files(&output), Err(Error::NoCurrentFiles)));
    store.mark_current(&[]).unwrap();
    assert!(!output.join(".recording.current").exists());
    store.clear_current().unwrap();
    drop(lock);
    assert!(store.lock().is_ok());
}

#[test]
fn reservations_share_a_timestamp_and_validate_their_sources() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    for names in [
        &[][..],
        &["mic-0"],
        &["mic-01"],
        &["mic-+1"],
        &["mic-"],
        &["speaker"],
        &["playback", "playback"],
        &["../playback"],
    ] {
        assert!(store.create_segments(at(1), &sources(names)).is_err());
    }
    assert!(store.create_segment(&at(1), "mic-x").is_err());
    let first = store.create_segment(&at(1), "mic-12").unwrap();
    let error = store.create_segment(&at(1), "mic-12").map(|_| ());
    assert!(
        error
            .unwrap_err()
            .to_string()
            .starts_with("reserve recording 2026/10/14/01-30-00.000000000-mic-12.opus: ")
    );
    let reserved = store
        .create_segments(at(1), &sources(&["mic-1", "mic-12", "playback"]))
        .unwrap();
    assert_ne!(reserved.at, at(1));
    let stamp = reserved.at.format("%H-%M-%S.%9f").to_string();
    for segment in &reserved.files {
        let name = segment.relative.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with(&stamp), "{name}");
    }
    assert!(dir.path().join(&first.relative).exists());
    assert!(
        !dir.path()
            .join("2026/10/14/01-30-00.000000000-mic-1.opus")
            .exists()
    );
    // A blocked day directory is an error rather than a collision to retry.
    fs::write(dir.path().join("2025"), "kept").unwrap();
    let blocked = Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap();
    assert!(
        store
            .create_segments(blocked, &sources(&["playback"]))
            .is_err()
    );
}

#[test]
fn logs_append_and_storage_stays_beneath_its_root() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("audio");
    let store = Store::open(&output).unwrap();
    store
        .open_log(at(1))
        .unwrap()
        .write_all(b"first\n")
        .unwrap();
    store
        .open_log(at(2))
        .unwrap()
        .write_all(b"second\n")
        .unwrap();
    assert_eq!(
        fs::read(output.join("2026/10/14/log.nljson")).unwrap(),
        b"first\nsecond\n"
    );
    symlink(dir.path(), output.join("2025")).unwrap();
    let escaped = Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap();
    assert!(store.create_segment(&escaped, "playback").is_err());
    assert!(Store::open("").is_err());
    let file = dir.path().join("file");
    fs::write(&file, "").unwrap();
    let error = Store::open(&file).map(|_| ()).unwrap_err().to_string();
    assert!(error.starts_with("create recording directory"), "{error}");
}

#[test]
fn invalid_and_foreign_snapshots_are_rejected_without_blocking() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let snapshot = dir.path().join(".recording.current");
    let segments = reserve(&store, at(3));
    let held = segments[0].relative.to_str().unwrap().to_owned();
    segments[0].file.try_lock().unwrap();
    for (content, accepted) in [
        ("not json".to_owned(), false),
        ("{}".into(), false),
        (r#"["../outside"]"#.into(), false),
        (r#"["/etc/hosts"]"#.into(), false),
        (r#"[""]"#.into(), false),
        (format!("[{held:?},{held:?}]"), false),
        (format!("[{held:?},\"2026\"]"), false),
        (" ".repeat(1 << 20) + "[]", false),
        (format!("[\"2026/missing.opus\",{held:?}]"), true),
        (format!("[{held:?}]\ntrailing"), true),
    ] {
        fs::write(&snapshot, &content).unwrap();
        let result = current_files(dir.path());
        assert_eq!(result.is_ok(), accepted, "{content:.60}: {result:?}");
    }
    for content in ["null", "[]", r#"["2026/missing.opus"]"#] {
        fs::write(&snapshot, content).unwrap();
        assert!(matches!(
            current_files(dir.path()),
            Err(Error::NoCurrentFiles)
        ));
    }
    fs::remove_file(&snapshot).unwrap();
    let fifo = dir.path().join("fifo");
    let path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: the path is a live, NUL-terminated string.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    symlink("fifo", &snapshot).unwrap();
    assert!(current_files(dir.path()).is_err());
    store.clear_current().unwrap();
    fs::write(&snapshot, r#"["fifo"]"#).unwrap();
    let error = current_files(dir.path()).unwrap_err().to_string();
    assert!(error.contains("does not reference a regular file"));
    fs::create_dir(dir.path().join("other")).unwrap();
    fs::create_dir(dir.path().join("other/.recording.current")).unwrap();
    assert!(current_files(dir.path().join("other")).is_err());
}

#[test]
fn publishing_rejects_foreign_and_replaced_segments_and_keeps_the_current_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join("audio");
    let store = Store::open(&output).unwrap();
    let active = store.create_segment(&at(1), "playback").unwrap();
    store.mark_current(&[&active]).unwrap();
    let expected = [output.join(&active.relative)];
    let other = Store::open(root.path().join("other")).unwrap();
    let foreign = other.create_segment(&at(1), "playback").unwrap();
    assert!(matches!(
        store.mark_current(&[&active, &foreign]),
        Err(Error::Invalid(_))
    ));
    assert_eq!(current_files(&output).unwrap(), expected);

    let mut replaced = store.create_segment(&at(2), "playback").unwrap();
    let reserved = output.join(&replaced.relative);
    fs::rename(&reserved, reserved.with_extension("saved")).unwrap();
    fs::write(&reserved, b"replacement belongs to another writer").unwrap();
    assert!(matches!(
        store.mark_current(&[&replaced]),
        Err(Error::Invalid(_))
    ));
    assert_eq!(current_files(&output).unwrap(), expected);
    assert_eq!(
        fs::read(&reserved).unwrap(),
        b"replacement belongs to another writer"
    );
    replaced.relative = "../outside".into();
    assert!(matches!(
        store.mark_current(&[&replaced]),
        Err(Error::Invalid(_))
    ));
    assert_eq!(current_files(&output).unwrap(), expected);

    // A segment another process locked cannot be published as ours.
    let contended = store.create_segment(&at(4), "playback").unwrap();
    let holder = fs::File::open(output.join(&contended.relative)).unwrap();
    holder.try_lock().unwrap();
    assert!(store.mark_current(&[&contended]).is_err());
    assert_eq!(current_files(&output).unwrap(), expected);
}
