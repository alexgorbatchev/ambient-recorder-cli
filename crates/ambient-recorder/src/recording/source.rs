use super::frame_duration;
use crate::{Error, Result, audio::Resampler, capture::MAX_FRAMES};
use chrono::{DateTime, Utc};

/// Mono conversion state for every channel in one capture session; the source
/// files can outlive it across microphone changes. Every chunk re-anchors to its
/// acquisition time, and every channel's position derives from the same clock.
pub struct Source {
    converters: Vec<Resampler>,
    rate: u32,
    input: u64,
    output: u64,
    anchor: DateTime<Utc>,
}
impl Source {
    /// Microphone channels are followed by one playback channel.
    pub fn new(rate: f64, microphones: usize) -> Result<Self> {
        if microphones == 0 {
            return Err(Error::Invalid("capture has no microphone channels".into()));
        }
        Ok(Self {
            converters: (0..=microphones)
                .map(|_| Resampler::new(rate))
                .collect::<Result<_>>()?,
            rate: rate as u32,
            input: 0,
            output: 0,
            anchor: Utc::now(),
        })
    }
    /// Convert one block of interleaved channels.
    pub fn write(
        &mut self,
        at: DateTime<Utc>,
        pcm: &[f32],
        persist: impl FnMut(DateTime<Utc>, &[Vec<f32>]) -> Result<()>,
    ) -> Result<()> {
        let channels = self.converters.len();
        let frames = pcm.len() / channels;
        if !pcm.len().is_multiple_of(channels) || frames > MAX_FRAMES {
            return Err(Error::Invalid("invalid interleaved capture block".into()));
        }
        let mut converted = Vec::with_capacity(channels);
        for (channel, converter) in self.converters.iter_mut().enumerate() {
            let samples: Vec<_> = pcm
                .iter()
                .skip(channel)
                .step_by(channels)
                .copied()
                .collect();
            converted.push(converter.push(&samples)?);
        }
        self.anchor = at - frame_duration(self.input, self.rate)?;
        self.input += frames as u64;
        self.persist(&converted, persist)
    }
    fn persist(
        &mut self,
        pcm: &[Vec<f32>],
        mut persist: impl FnMut(DateTime<Utc>, &[Vec<f32>]) -> Result<()>,
    ) -> Result<()> {
        let frames = pcm[0].len();
        if pcm.iter().any(|samples| samples.len() != frames) {
            return Err(Error::Invalid(
                "sample-rate converters returned unaligned source frames".into(),
            ));
        }
        if frames > 0 {
            persist(self.anchor + frame_duration(self.output, 48_000)?, pcm)?;
            self.output += frames as u64;
        }
        Ok(())
    }
    pub fn finish(
        &mut self,
        persist: impl FnMut(DateTime<Utc>, &[Vec<f32>]) -> Result<()>,
    ) -> Result<()> {
        let tail = self
            .converters
            .iter_mut()
            .map(Resampler::finish)
            .collect::<Result<Vec<_>>>()?;
        self.persist(&tail, persist)
    }
}
