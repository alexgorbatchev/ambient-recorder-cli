mod commands;
mod runtime;
mod source;
mod tracks;
mod watchdog;
use crate::{Error, Result};
pub use commands::{Commands, Completed};
pub use runtime::{RunConfig, Timing, run};
pub use source::Source;
pub use tracks::{Event, Tracks};
pub use watchdog::Watchdog;

/// Divide before multiplying so recordings spanning months cannot overflow a
/// nanosecond intermediate even when the final duration is representable.
pub fn frame_duration(frames: u64, rate: u32) -> Result<chrono::Duration> {
    if rate == 0 {
        return Err(Error::Invalid("sample rate is zero".into()));
    }
    let seconds = frames / u64::from(rate);
    let nanos = frames % u64::from(rate) * 1_000_000_000 / u64::from(rate);
    chrono::Duration::new(
        i64::try_from(seconds).map_err(|_| Error::Invalid("frame duration overflow".into()))?,
        nanos as u32,
    )
    .ok_or_else(|| Error::Invalid("frame duration overflow".into()))
}
