use super::frame_duration;
use crate::{
    Error, Result,
    audio::{Encoder, EncoderConfig},
    storage::{Segment, Store},
};
use chrono::{DateTime, FixedOffset, TimeZone, Timelike};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
};

const PLAYBACK: &str = "playback";
static SILENCE: [f32; 4800] = [0.; 4800];

#[derive(Debug)]
pub enum Event {
    Opened {
        path: PathBuf,
        source: String,
        acquired_at: DateTime<FixedOffset>,
    },
    Closed {
        path: PathBuf,
        source: String,
        frames: u64,
        error: Option<String>,
    },
}

/// One mono source file and its encoder.
struct Track {
    source: String,
    segment: Segment,
    encoder: Option<Encoder<File>>,
    frames: u64,
}
impl Track {
    fn open(&mut self, config: EncoderConfig) -> Result<()> {
        self.encoder = Some(Encoder::new(self.segment.file.try_clone()?, config)?);
        Ok(())
    }
    fn write(&mut self, pcm: &[f32]) -> Result<()> {
        self.encoder
            .as_mut()
            .ok_or_else(|| Error::Invalid("recording source has no encoder".into()))?
            .write(pcm)?;
        self.frames += pcm.len() as u64;
        Ok(())
    }
    fn silence(&mut self, mut frames: u64) -> Result<()> {
        while frames > 0 {
            let count = frames.min(SILENCE.len() as u64);
            self.write(&SILENCE[..count as usize])?;
            frames -= count;
        }
        Ok(())
    }
    fn close(&mut self) -> Vec<Error> {
        let mut errors = Vec::new();
        if let Some(mut encoder) = self.encoder.take()
            && let Err(error) = encoder.finish()
        {
            errors.push(error);
        }
        if let Err(error) = self.segment.file.sync_all() {
            errors.push(error.into());
        }
        errors
    }
}

/// Source files sharing a timestamp, with microphones in order before playback.
struct Group {
    tracks: Vec<Track>,
    started: DateTime<FixedOffset>,
    reserved: DateTime<FixedOffset>,
    hour: String,
    frames: u64,
}

type CurrentHandler = Box<dyn FnMut(&[PathBuf])>;

/// Synchronized mono files. Surviving encoders continue through capture handovers;
/// an additional microphone is padded from the group's common start, and a missing
/// one stays silent until the group rotates.
pub struct Tracks {
    store: Arc<Store>,
    config: EncoderConfig,
    group: Option<Group>,
    current: Option<CurrentHandler>,
    events: Vec<Event>,
}
fn microphone(number: usize) -> String {
    format!("mic-{number}")
}
impl Tracks {
    pub fn new(store: Arc<Store>, config: EncoderConfig) -> Result<Self> {
        if config.sample_rate != 48_000
            || !(6000..=128000).contains(&config.bitrate)
            || !(0..=10).contains(&config.complexity)
        {
            return Err(Error::Invalid(
                "recording requires 48000 Hz, bitrate 6000..128000 and complexity 0..10".into(),
            ));
        }
        Ok(Self {
            store,
            config,
            group: None,
            current: None,
            events: Vec::new(),
        })
    }
    /// Receive absolute source paths when they change; an empty list means closed.
    pub fn on_current(&mut self, handler: impl FnMut(&[PathBuf]) + 'static) {
        self.current = Some(Box::new(handler));
    }
    pub fn events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
    fn path(&self, relative: &Path) -> PathBuf {
        self.store.path().join(relative)
    }
    /// Write one block of microphone channels followed by playback.
    pub fn write<Tz: TimeZone>(&mut self, at: DateTime<Tz>, pcm: &[Vec<f32>]) -> Result<()>
    where
        Tz::Offset: std::fmt::Display,
    {
        let [microphones @ .., playback] = pcm else {
            return Err(Error::Invalid(
                "capture requires microphone channels and playback".into(),
            ));
        };
        if microphones.is_empty() {
            return Err(Error::Invalid(
                "capture requires microphone channels and playback".into(),
            ));
        }
        if microphones.iter().any(|pcm| pcm.len() != playback.len()) {
            return Err(Error::Invalid(
                "source channels have different frame counts".into(),
            ));
        }
        let mut offset = 0;
        while offset < playback.len() {
            let start = at
                .clone()
                .checked_add_signed(frame_duration(offset as u64, 48_000)?)
                .ok_or_else(|| Error::Invalid("acquisition timestamp overflow".into()))?;
            let hour = start.format("%Y/%m/%d/%H%z").to_string();
            let nanos = (3600 - u64::from(start.minute()) * 60 - u64::from(start.second()))
                * 1_000_000_000
                - u64::from(start.nanosecond());
            let count = (nanos * 48_000)
                .div_ceil(1_000_000_000)
                .min((playback.len() - offset) as u64) as usize;
            if self.group.as_ref().is_none_or(|group| group.hour != hour) {
                self.close()?;
                self.open(start, hour, microphones.len())?;
            }
            self.add_microphones(microphones.len())?;
            let group = self.group.as_mut().expect("opened source group");
            let range = offset..offset + count;
            let last = group.tracks.len() - 1;
            for (index, track) in group.tracks.iter_mut().enumerate() {
                if index == last {
                    track.write(&playback[range.clone()])?;
                } else if let Some(pcm) = microphones.get(index) {
                    track.write(&pcm[range.clone()])?;
                } else {
                    track.silence(count as u64)?;
                }
            }
            group.frames += count as u64;
            offset += count;
        }
        Ok(())
    }
    fn open<Tz: TimeZone>(
        &mut self,
        at: DateTime<Tz>,
        hour: String,
        microphones: usize,
    ) -> Result<()>
    where
        Tz::Offset: std::fmt::Display,
    {
        let sources: Vec<_> = (1..=microphones)
            .map(microphone)
            .chain([PLAYBACK.into()])
            .collect();
        let reserved = self.store.create_segments(at.clone(), &sources)?;
        let started = at.fixed_offset();
        // Own every reserved descriptor before initializing encoders so each failure
        // finalizes and closes the entire group.
        self.group = Some(Group {
            tracks: sources
                .into_iter()
                .zip(reserved.files)
                .map(|(source, segment)| Track {
                    source,
                    segment,
                    encoder: None,
                    frames: 0,
                })
                .collect(),
            started,
            reserved: reserved.at.fixed_offset(),
            hour,
            frames: 0,
        });
        let config = self.config;
        let group = self.group.as_mut().expect("reserved source group");
        for track in &mut group.tracks {
            if let Err(error) = track.open(config) {
                return self.abandon(error);
            }
            self.events.push(Event::Opened {
                path: self.store.path().join(&track.segment.relative),
                source: track.source.clone(),
                acquired_at: started,
            });
        }
        match self.publish() {
            Ok(()) => Ok(()),
            Err(error) => self.abandon(error),
        }
    }
    fn abandon(&mut self, error: Error) -> Result<()> {
        let mut errors = vec![error];
        if let Err(error) = self.close() {
            errors.push(error);
        }
        crate::join(errors)
    }
    fn add_microphones(&mut self, count: usize) -> Result<()> {
        let group = self.group.as_mut().expect("opened source group");
        let existing = group.tracks.len() - 1;
        if count <= existing {
            return Ok(());
        }
        for index in existing..count {
            let source = microphone(index + 1);
            let segment = self.store.create_segment(&group.reserved, &source)?;
            group.tracks.insert(
                index,
                Track {
                    source: source.clone(),
                    segment,
                    encoder: None,
                    frames: 0,
                },
            );
            let track = &mut group.tracks[index];
            track.open(self.config)?;
            track.silence(group.frames)?;
            self.events.push(Event::Opened {
                path: self.store.path().join(&track.segment.relative),
                source,
                acquired_at: group.started,
            });
        }
        self.publish()
    }
    fn publish(&mut self) -> Result<()> {
        let group = self.group.as_ref().expect("opened source group");
        let segments: Vec<_> = group.tracks.iter().map(|track| &track.segment).collect();
        self.store.mark_current(&segments)?;
        let paths: Vec<_> = segments
            .iter()
            .map(|segment| self.path(&segment.relative))
            .collect();
        if let Some(handler) = self.current.as_mut() {
            handler(&paths);
        }
        Ok(())
    }
    pub fn sync(&self) -> Result<()> {
        let mut errors = Vec::new();
        for track in self.group.iter().flat_map(|group| &group.tracks) {
            if let Err(error) = track.segment.file.sync_all() {
                errors.push(error.into());
            }
        }
        crate::join(errors)
    }
    pub fn close(&mut self) -> Result<()> {
        let Some(group) = self.group.take() else {
            return Ok(());
        };
        if let Some(handler) = self.current.as_mut() {
            handler(&[]);
        }
        let mut errors: Vec<_> = self.store.clear_current().err().into_iter().collect();
        for mut track in group.tracks {
            let failures = track.close();
            self.events.push(Event::Closed {
                path: self.path(&track.segment.relative),
                source: track.source,
                frames: track.frames,
                error: (!failures.is_empty()).then(|| crate::display_errors(&failures)),
            });
            errors.extend(failures);
        }
        crate::join(errors)
    }
}
impl Drop for Tracks {
    fn drop(&mut self) {
        let _ = self.close();
    }
}
