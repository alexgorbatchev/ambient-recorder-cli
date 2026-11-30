use ambient_recorder::{
    Error,
    audio::EncoderConfig,
    recording::{Event, Tracks},
    storage::{Store, current_files},
};
use chrono::{DateTime, TimeZone, Timelike, Utc};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

fn decoded(path: &Path) -> Vec<f32> {
    let output = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "f32le", "-acodec", "pcm_f32le", "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
        .stdout
        .as_chunks()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect()
}
fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0., |peak, v| peak.max(v.abs()))
}
/// Equal-length channels, each a tone with its own amplitude.
fn block(frames: usize, amplitudes: &[f32]) -> Vec<Vec<f32>> {
    amplitudes
        .iter()
        .map(|amplitude| {
            (0..frames)
                .map(|frame| amplitude * (frame as f32 * 0.05).sin())
                .collect()
        })
        .collect()
}
struct Fixture {
    dir: tempfile::TempDir,
    tracks: Tracks,
    current: Arc<Mutex<Vec<Vec<PathBuf>>>>,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path()).unwrap());
        let mut tracks = Tracks::new(store, EncoderConfig::default()).unwrap();
        let current: Arc<Mutex<Vec<Vec<PathBuf>>>> = Arc::default();
        let observed = current.clone();
        tracks.on_current(move |paths| observed.lock().unwrap().push(paths.to_vec()));
        Self {
            dir,
            tracks,
            current,
        }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
}
fn at(hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 10, 14, hour, minute, second)
        .unwrap()
}

#[test]
fn every_source_has_its_own_mono_file_and_the_group_rotates_at_the_hour() {
    let mut f = Fixture::new();
    let start = at(1, 59, 59).with_nanosecond(500_000_000).unwrap();
    f.tracks
        .write(start, &block(48_000, &[0.8, 0.4, 0.1]))
        .unwrap();
    let open = current_files(f.dir.path()).unwrap();
    let rotated: Vec<_> = ["mic-1", "mic-2", "playback"]
        .map(|source| f.path(&format!("2026/10/14/02-00-00.000000000-{source}.opus")))
        .into();
    assert_eq!(open, rotated);
    f.tracks.sync().unwrap();
    f.tracks.close().unwrap();
    f.tracks.close().unwrap();
    f.tracks.sync().unwrap();
    assert!(matches!(
        current_files(f.dir.path()),
        Err(Error::NoCurrentFiles)
    ));
    let first: Vec<_> = ["mic-1", "mic-2", "playback"]
        .map(|source| f.path(&format!("2026/10/14/01-59-59.500000000-{source}.opus")))
        .into();
    assert_eq!(
        *f.current.lock().unwrap(),
        [first.clone(), vec![], rotated.clone(), vec![]]
    );
    for (group, amplitude) in [&first, &rotated].into_iter().flat_map(|group| {
        group
            .iter()
            .zip([0.8f32, 0.4, 0.1])
            .collect::<Vec<_>>()
            .into_iter()
    }) {
        let samples = decoded(group);
        assert_eq!(samples.len(), 24_000);
        let loudest = peak(&samples[4_800..]);
        assert!(
            (loudest - amplitude).abs() < amplitude * 0.3,
            "{group:?}: {loudest}"
        );
    }
    let events = f.tracks.events();
    let sources: Vec<_> = events
        .iter()
        .map(|event| match event {
            Event::Opened {
                source,
                acquired_at,
                ..
            } => format!("open {source} {}", acquired_at.format("%H:%M:%S%.3f")),
            Event::Closed {
                source,
                frames,
                error,
                ..
            } => format!("close {source} {frames} {error:?}"),
        })
        .collect();
    assert_eq!(
        sources,
        [
            "open mic-1 01:59:59.500",
            "open mic-2 01:59:59.500",
            "open playback 01:59:59.500",
            "close mic-1 24000 None",
            "close mic-2 24000 None",
            "close playback 24000 None",
            "open mic-1 02:00:00.000",
            "open mic-2 02:00:00.000",
            "open playback 02:00:00.000",
            "close mic-1 24000 None",
            "close mic-2 24000 None",
            "close playback 24000 None",
        ]
    );
}

#[test]
fn appearing_channels_are_padded_and_disappearing_channels_stay_silent_until_rotation() {
    let mut f = Fixture::new();
    f.tracks
        .write(at(12, 0, 0), &block(24_000, &[0.8, 0.5]))
        .unwrap();
    f.tracks
        .write(at(12, 0, 1), &block(24_000, &[0.8, 0.6, 0.5]))
        .unwrap();
    let names: Vec<_> = ["mic-1", "mic-2", "playback"]
        .map(|source| f.path(&format!("2026/10/14/12-00-00.000000000-{source}.opus")))
        .into();
    assert_eq!(current_files(f.dir.path()).unwrap(), names);
    f.tracks
        .write(at(12, 0, 2), &block(24_000, &[0.8, 0.5]))
        .unwrap();
    // The next group holds only the channels then present.
    f.tracks
        .write(at(13, 0, 0), &block(480, &[0.8, 0.5]))
        .unwrap();
    assert_eq!(current_files(f.dir.path()).unwrap().len(), 2);
    f.tracks.close().unwrap();
    let mic2 = decoded(&names[1]);
    assert_eq!(mic2.len(), 72_000);
    assert!(peak(&mic2[..23_000]) < 0.02);
    assert!(peak(&mic2[26_000..46_000]) > 0.4);
    assert!(peak(&mic2[52_000..]) < 0.02);
    for path in [&names[0], &names[2]] {
        let samples = decoded(path);
        assert_eq!(samples.len(), 72_000);
        assert!(peak(&samples[60_000..]) > 0.3);
    }
}

#[test]
fn daylight_saving_repeated_hour_and_large_frame_duration_keep_acquired_boundaries() {
    let mut f = Fixture::new();
    let start = Utc
        .with_ymd_and_hms(2026, 11, 1, 8, 59, 59)
        .unwrap()
        .with_nanosecond(500_000_000)
        .unwrap()
        .with_timezone(&chrono_tz::America::Los_Angeles);
    f.tracks.write(start, &block(48_000, &[0., 0.])).unwrap();
    f.tracks.close().unwrap();
    let groups: Vec<_> = f
        .current
        .lock()
        .unwrap()
        .iter()
        .filter(|paths| !paths.is_empty())
        .cloned()
        .collect();
    assert_eq!(groups.len(), 2);
    for path in groups.iter().flatten() {
        assert_eq!(decoded(path).len(), 24_000);
    }
    use ambient_recorder::recording::frame_duration;
    assert_eq!(
        frame_duration(48_000 * 86_400 * 365, 48_000).unwrap(),
        chrono::Duration::days(365)
    );
    assert!(frame_duration(1, 0).is_err());
    let max_seconds = chrono::Duration::MAX.num_seconds() as u64;
    assert_eq!(
        frame_duration(max_seconds, 1).unwrap(),
        chrono::Duration::seconds(max_seconds as i64)
    );
    for frames in [max_seconds + 1, u64::MAX] {
        assert!(matches!(
            frame_duration(frames, 1),
            Err(Error::Invalid(message)) if message == "frame duration overflow"
        ));
    }
}

#[test]
fn malformed_blocks_open_nothing() {
    let mut f = Fixture::new();
    for pcm in [
        vec![],
        vec![vec![0.; 4]],
        vec![vec![0.; 4], vec![0.; 3]],
        vec![vec![0.; 3], vec![0.; 4], vec![0.; 4]],
    ] {
        assert!(matches!(
            f.tracks.write(at(1, 0, 0), &pcm),
            Err(Error::Invalid(_))
        ));
    }
    f.tracks.write(at(1, 0, 0), &block(0, &[0., 0.])).unwrap();
    assert!(f.tracks.events().is_empty());
    assert_eq!(std::fs::read_dir(f.dir.path()).unwrap().count(), 0);
    let store = Arc::new(Store::open(f.dir.path()).unwrap());
    assert!(matches!(
        Tracks::new(
            store,
            EncoderConfig {
                sample_rate: 44_100,
                ..Default::default()
            }
        ),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn reservation_collisions_never_overwrite_and_channel_collisions_fail_the_group() {
    let mut f = Fixture::new();
    let occupied = f.path("2026/10/14/12-00-00.000000000-playback.opus");
    std::fs::create_dir_all(occupied.parent().unwrap()).unwrap();
    std::fs::write(&occupied, "kept").unwrap();
    f.tracks
        .write(at(12, 0, 0), &block(480, &[0.1, 0.1]))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&occupied).unwrap(), "kept");
    assert!(
        !f.path("2026/10/14/12-00-00.000000000-mic-1.opus").exists(),
        "a partial reservation leaves no empty files"
    );
    let open = current_files(f.dir.path()).unwrap();
    assert_eq!(open.len(), 2);
    // An added microphone must use the group's timestamp; an occupied path is an
    // error that storage recovery answers with a new group.
    let added = open[0]
        .to_str()
        .unwrap()
        .replace("-mic-1.opus", "-mic-2.opus");
    std::fs::write(&added, "kept").unwrap();
    f.tracks
        .write(at(12, 0, 1), &block(480, &[0.1, 0.1, 0.1]))
        .unwrap_err();
    f.tracks.close().unwrap();
    assert_eq!(std::fs::read_to_string(&added).unwrap(), "kept");
}

#[test]
fn snapshot_failures_preserve_foreign_entries_and_still_finalize_owned_audio() {
    let mut f = Fixture::new();
    let snapshot = f.path(".recording.current");
    std::fs::create_dir(&snapshot).unwrap();
    std::fs::write(snapshot.join("keep"), "foreign entry").unwrap();
    let error = f
        .tracks
        .write(at(12, 0, 0), &block(480, &[0.1, 0.1]))
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("publish current recording files")
    );
    assert_eq!(
        std::fs::read_to_string(snapshot.join("keep")).unwrap(),
        "foreign entry"
    );
    assert_eq!(
        std::fs::read_dir(f.dir.path())
            .unwrap()
            .filter(|entry| entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_str()
                .unwrap()
                .starts_with(".recording.current."))
            .count(),
        0,
        "the temporary snapshot is removed"
    );
    // Both opened files were finalized, unlocked and reported.
    let closed = f
        .tracks
        .events()
        .into_iter()
        .filter(|event| {
            matches!(
                event,
                Event::Closed {
                    frames: 0,
                    error: None,
                    ..
                }
            )
        })
        .count();
    assert_eq!(closed, 2);
    for source in ["mic-1", "playback"] {
        let path = f.path(&format!("2026/10/14/12-00-00.000000000-{source}.opus"));
        std::fs::File::open(path).unwrap().try_lock().unwrap();
    }
    std::fs::remove_file(snapshot.join("keep")).unwrap();
    std::fs::remove_dir(&snapshot).unwrap();

    f.tracks
        .write(at(12, 0, 1), &block(480, &[0.1, 0.1]))
        .unwrap();
    let paths = current_files(f.dir.path()).unwrap();
    std::fs::remove_file(&snapshot).unwrap();
    std::fs::create_dir(&snapshot).unwrap();
    std::fs::write(snapshot.join("keep"), "foreign entry").unwrap();
    let error = f.tracks.close().unwrap_err();
    assert!(error.to_string().contains("clear current recording files"));
    for path in paths {
        assert_eq!(decoded(&path).len(), 480);
        std::fs::File::open(path).unwrap().try_lock().unwrap();
    }
    f.tracks.close().unwrap();
    assert_eq!(
        std::fs::read_to_string(snapshot.join("keep")).unwrap(),
        "foreign entry"
    );
}
