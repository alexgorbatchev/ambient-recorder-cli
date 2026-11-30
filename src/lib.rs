/// The release this executable reports; `RECORDER_VERSION` replaces it at build time.
pub const VERSION: &str = match option_env!("RECORDER_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

mod app;
pub mod cli;
mod completion;
mod output;
pub use ambient_recorder::{Error, Result};
pub use app::{App, Prepared, prepare};
