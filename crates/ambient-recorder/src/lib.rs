//! Native audio recording primitives and lifecycle management.
pub mod audio;
pub mod capture;
pub mod config;
pub mod display;
pub mod journal;
pub mod launchd;
pub mod microphone;
pub mod recording;
pub mod service_info;
pub mod storage;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("{context}: {source}")]
    Context {
        context: String,
        #[source]
        source: Box<Error>,
    },
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Plist(#[from] plist::Error),
    #[error("launchctl {arguments}: {}: {}", String::from_utf8_lossy(.output).trim(), display_status(.status))]
    Command {
        arguments: String,
        status: std::process::ExitStatus,
        output: Vec<u8>,
    },
    #[error("no recording files are currently open")]
    NoCurrentFiles,
    #[error("audio codec: {0}")]
    Codec(String),
    #[error("operation cancelled")]
    Cancelled,
    #[error("native capture requires macOS 14.2 or later")]
    UnsupportedPlatform,
    #[error("native capture cleanup failed; process restart required: {0}")]
    Cleanup(String),
    #[error("{}", display_errors(.0))]
    Multiple(Vec<Error>),
}
pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn display_errors(errors: &[Error]) -> String {
    errors
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}
pub(crate) fn display_status(status: &std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("exit status {code}"),
        (None, Some(libc::SIGKILL)) => "signal: killed".into(),
        (None, Some(libc::SIGTERM)) => "signal: terminated".into(),
        (None, signal) => format!("signal: {}", signal.unwrap_or_default()),
    }
}
/// Combine failures without discarding any of them.
pub(crate) fn join(mut errors: Vec<Error>) -> Result<()> {
    match errors.len() {
        0 => Ok(()),
        1 => Err(errors.remove(0)),
        _ => Err(Error::Multiple(errors)),
    }
}
pub(crate) trait Context<T> {
    fn with_context(self, context: impl FnOnce() -> String) -> Result<T>;
    fn context(self, context: &str) -> Result<T>
    where
        Self: Sized,
    {
        self.with_context(|| context.into())
    }
}
impl<T, E: Into<Error>> Context<T> for std::result::Result<T, E> {
    fn with_context(self, context: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|error| Error::Context {
            context: context(),
            source: Box::new(error.into()),
        })
    }
}
