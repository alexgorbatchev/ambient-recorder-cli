//! Reserves recording segments, opens daily diagnostic logs and publishes the
//! snapshot of open source files.
use crate::{Context, Error, Result};
use cap_fs_ext::OpenOptionsSyncExt;
use cap_std::{
    ambient_authority,
    fs::{Dir, DirBuilder, DirBuilderExt, OpenOptions, OpenOptionsExt},
};
use chrono::{DateTime, Local, TimeZone};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs::{self, File, TryLockError},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt as _, MetadataExt},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const CURRENT: &str = ".recording.current";
const MAX_CURRENT_SIZE: u64 = 1 << 20;

pub struct Store {
    root: Dir,
    path: PathBuf,
}
pub struct Segment {
    pub file: File,
    pub relative: PathBuf,
    root: PathBuf,
}
/// One reservation with a common timestamp for all source files.
pub struct Segments<Tz: TimeZone> {
    pub at: DateTime<Tz>,
    pub files: Vec<Segment>,
}
impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if path.as_ref().as_os_str().is_empty() {
            return Err(Error::Invalid("recording directory is empty".into()));
        }
        let path = crate::config::absolute(path)?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&path)
            .with_context(|| format!("create recording directory {}", path.display()))?;
        Ok(Self {
            root: Dir::open_ambient_dir(&path, ambient_authority())
                .with_context(|| format!("open recording directory {}", path.display()))?,
            path,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    fn day<Tz: TimeZone>(&self, at: &DateTime<Tz>) -> Result<PathBuf>
    where
        Tz::Offset: std::fmt::Display,
    {
        let path = PathBuf::from(at.format("%Y/%m/%d").to_string());
        self.root
            .create_dir_with(&path, DirBuilder::new().recursive(true).mode(0o700))
            .context("create daily recording directory")?;
        Ok(path)
    }
    /// Reserve one source at the exact timestamp without overwriting.
    pub fn create_segment<Tz: TimeZone>(&self, at: &DateTime<Tz>, source: &str) -> Result<Segment>
    where
        Tz::Offset: std::fmt::Display,
    {
        if !valid_source(source) {
            return Err(Error::Invalid(format!(
                "invalid recording source {source:?}"
            )));
        }
        let relative = self.segment_path(at, source)?;
        self.reserve(relative.clone())
            .with_context(|| format!("reserve recording {}", relative.display()))
    }
    fn segment_path<Tz: TimeZone>(&self, at: &DateTime<Tz>, source: &str) -> Result<PathBuf>
    where
        Tz::Offset: std::fmt::Display,
    {
        Ok(self
            .day(at)?
            .join(format!("{}-{source}.opus", at.format("%H-%M-%S.%9f"))))
    }
    fn reserve(&self, relative: PathBuf) -> std::io::Result<Segment> {
        let file = self.root.open_with(
            &relative,
            OpenOptions::new().write(true).create_new(true).mode(0o600),
        )?;
        Ok(Segment {
            file: file.into_std(),
            relative,
            root: self.path.clone(),
        })
    }
    /// Reserve every source at the same timestamp. A collision retries the entire
    /// reservation at the current clock after removing only its empty files.
    pub fn create_segments<Tz: TimeZone>(
        &self,
        mut at: DateTime<Tz>,
        sources: &[String],
    ) -> Result<Segments<Tz>>
    where
        Tz::Offset: std::fmt::Display,
    {
        if sources.is_empty() {
            return Err(Error::Invalid("recording sources are empty".into()));
        }
        let mut seen = HashSet::new();
        if let Some(source) = sources
            .iter()
            .find(|source| !valid_source(source) || !seen.insert(source.as_str()))
        {
            return Err(Error::Invalid(format!(
                "invalid or duplicate recording source {source:?}"
            )));
        }
        loop {
            let mut files = Vec::with_capacity(sources.len());
            let mut failure = None;
            for source in sources {
                let relative = self.segment_path(&at, source)?;
                match self.reserve(relative.clone()) {
                    Ok(segment) => files.push(segment),
                    Err(error) => {
                        failure = Some((relative, error));
                        break;
                    }
                }
            }
            let Some((relative, failure)) = failure else {
                return Ok(Segments { at, files });
            };
            let collision = failure.kind() == std::io::ErrorKind::AlreadyExists;
            let mut errors = vec![Error::Context {
                context: format!("reserve recording {}", relative.display()),
                source: Box::new(failure.into()),
            }];
            for segment in files {
                if let Err(error) = self.root.remove_file(&segment.relative) {
                    errors.push(error.into());
                }
            }
            if !collision || errors.len() > 1 {
                crate::join(errors)?;
            }
            at = Local::now().with_timezone(&at.timezone());
        }
    }
    pub fn open_log<Tz: TimeZone>(&self, at: DateTime<Tz>) -> Result<File>
    where
        Tz::Offset: std::fmt::Display,
    {
        Ok(self
            .root
            .open_with(
                self.day(&at)?.join("log.nljson"),
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .append(true)
                    .mode(0o600),
            )
            .context("open daily diagnostic log")?
            .into_std())
    }
    pub fn lock(&self) -> Result<File> {
        let file = self
            .root
            .open_with(
                ".recording.lock",
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .mode(0o600),
            )
            .context("open recording lock")?
            .into_std();
        file.try_lock()
            .map_err(lock_error)
            .context("lock recording directory (another recorder may be active)")?;
        Ok(file)
    }
    /// Atomically publish all initialized source segments. Their exclusive locks
    /// remain held until the recorder closes the file descriptors.
    pub fn mark_current(&self, segments: &[&Segment]) -> Result<()> {
        if segments.is_empty() {
            return self.clear_current();
        }
        for segment in segments {
            if segment.root != self.path || !is_local(&segment.relative) {
                return Err(Error::Invalid(
                    "recording segment belongs to another storage directory".into(),
                ));
            }
            let on_disk = self.root.open(&segment.relative)?.into_std().metadata()?;
            let opened = segment.file.metadata()?;
            if on_disk.dev() != opened.dev() || on_disk.ino() != opened.ino() || !opened.is_file() {
                return Err(Error::Invalid(
                    "recording segment no longer identifies its reserved regular file".into(),
                ));
            }
            segment
                .file
                .try_lock()
                .map_err(lock_error)
                .context("lock current recording file")?;
        }
        let paths: Vec<&Path> = segments.iter().map(|s| s.relative.as_path()).collect();
        let data = serde_json::to_vec(&paths)?;
        static SNAPSHOT: AtomicU64 = AtomicU64::new(0);
        let temporary = format!(
            "{CURRENT}.{}-{}",
            std::process::id(),
            SNAPSHOT.fetch_add(1, Ordering::Relaxed)
        );
        let published = self
            .root
            .open_with(
                &temporary,
                OpenOptions::new().write(true).create_new(true).mode(0o600),
            )
            .and_then(|mut file| file.write_all(&data))
            .context("write current recording snapshot")
            .and_then(|()| {
                self.root
                    .rename(&temporary, &self.root, CURRENT)
                    .context("publish current recording files")
            });
        let Err(error) = published else {
            return Ok(());
        };
        let mut errors = vec![error];
        match self.root.remove_file(&temporary) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => errors.push(error.into()),
            _ => {}
        }
        crate::join(errors)
    }
    /// Remove the snapshot before segment finalization.
    pub fn clear_current(&self) -> Result<()> {
        match self.root.remove_file(CURRENT) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(error).context("clear current recording files")
            }
            _ => Ok(()),
        }
    }
}
fn valid_source(source: &str) -> bool {
    source == "playback"
        || source.strip_prefix("mic-").is_some_and(|number| {
            number
                .parse::<u32>()
                .is_ok_and(|value| value > 0 && value.to_string() == number)
        })
}
fn is_local(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}
fn lock_error(error: TryLockError) -> Error {
    match error {
        TryLockError::WouldBlock => Error::Io(std::io::Error::from_raw_os_error(libc::EWOULDBLOCK)),
        TryLockError::Error(error) => Error::Io(error),
    }
}
fn current_error(error: std::io::Error) -> Error {
    if error.kind() == std::io::ErrorKind::NotFound {
        Error::NoCurrentFiles
    } else {
        Error::Context {
            context: "read current recording files".into(),
            source: Box::new(error.into()),
        }
    }
}
/// Take a snapshot without creating storage or opening capture. Every returned
/// segment still has its recorder-owned exclusive lock.
pub fn current_files(directory: impl AsRef<Path>) -> Result<Vec<PathBuf>> {
    let directory = crate::config::absolute(directory).context("resolve recording directory")?;
    let root = Dir::open_ambient_dir(&directory, ambient_authority()).map_err(current_error)?;
    let file = root
        .open_with(CURRENT, OpenOptions::new().read(true).nonblock(true))
        .map_err(current_error)?
        .into_std();
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_CURRENT_SIZE {
        return Err(Error::Invalid("invalid current recording snapshot".into()));
    }
    let targets: Option<Vec<PathBuf>> = Deserialize::deserialize(
        &mut serde_json::Deserializer::from_reader(file.take(MAX_CURRENT_SIZE)),
    )
    .context("read current recording snapshot")?;
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for target in targets.unwrap_or_default() {
        if !is_local(&target) || !seen.insert(target.clone()) {
            return Err(Error::Invalid("invalid current recording path".into()));
        }
        match current_file(&root, &target) {
            Ok(()) => paths.push(directory.join(target)),
            Err(Error::NoCurrentFiles) => {}
            Err(error) => return Err(error),
        }
    }
    if paths.is_empty() {
        Err(Error::NoCurrentFiles)
    } else {
        Ok(paths)
    }
}
fn current_file(root: &Dir, target: &Path) -> Result<()> {
    let file = root
        .open_with(target, OpenOptions::new().read(true).nonblock(true))
        .map_err(current_error)?
        .into_std();
    if !file.metadata()?.is_file() {
        return Err(Error::Invalid(
            "current recording path does not reference a regular file".into(),
        ));
    }
    // Shared probes coexist and cannot mistake another query for the recorder.
    match file.try_lock_shared() {
        Err(TryLockError::WouldBlock) => Ok(()),
        Ok(()) => Err(Error::NoCurrentFiles),
        Err(TryLockError::Error(error)) => Err(error).context("check current recording lock"),
    }
}
