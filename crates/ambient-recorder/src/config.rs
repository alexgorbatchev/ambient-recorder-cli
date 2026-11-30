use crate::{Context, Error, Result, microphone::Preferences};
use fundu::{CustomDurationParser, CustomTimeUnit, TimeUnit};
use serde::Deserialize;
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

/// Default locations, resolved when they are needed so that an unusable base
/// affects only the operations that depend on it.
#[derive(Clone, Debug)]
pub struct Paths {
    home: PathBuf,
    config: Option<PathBuf>,
    data: Option<PathBuf>,
}
impl Paths {
    pub fn new(home: PathBuf, config: Option<PathBuf>, data: Option<PathBuf>) -> Self {
        Self { home, config, data }
    }
    pub fn from_environment() -> Self {
        Self::new(
            crate::display::home_dir(),
            std::env::var_os("XDG_CONFIG_HOME").map(Into::into),
            std::env::var_os("XDG_DATA_HOME").map(Into::into),
        )
    }
    fn base(&self, value: Option<&PathBuf>, fallback: &str, variable: &str) -> Result<PathBuf> {
        if let Some(value) = value.filter(|path| !path.as_os_str().is_empty()) {
            if !value.is_absolute() {
                return Err(Error::Invalid(format!(
                    "{variable} must be an absolute path: {}",
                    crate::display::quote(&value.display().to_string())
                )));
            }
            Ok(value.clone())
        } else if self.home.as_os_str().is_empty() {
            Err(Error::Invalid(
                "resolve user directory: $HOME is not defined".into(),
            ))
        } else {
            Ok(self.home.join(fallback))
        }
    }
    pub fn config(&self) -> Result<PathBuf> {
        Ok(self
            .base(self.config.as_ref(), ".config", "XDG_CONFIG_HOME")?
            .join("ambient-recorder/config.toml"))
    }
    pub fn output(&self) -> Result<PathBuf> {
        Ok(self
            .base(self.data.as_ref(), ".local/share", "XDG_DATA_HOME")?
            .join("ambient-recorder"))
    }
    pub fn resolve_config(&self, path: Option<&Path>) -> Result<PathBuf> {
        let path = match path.filter(|path| !path.as_os_str().is_empty()) {
            Some(path) => path.to_owned(),
            None => self.config()?,
        };
        absolute(path).context("resolve configuration path")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub input: Input,
    pub output: Output,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub microphones: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// Executable and literal arguments run for each finalized source file.
    pub on_close_command: Vec<String>,
    pub dir: PathBuf,
    pub bitrate: i64,
    pub complexity: i64,
    pub sync_interval: String,
}
#[derive(Default)]
pub struct Overrides {
    pub output: Option<PathBuf>,
    pub bitrate: Option<i64>,
    pub complexity: Option<i64>,
    pub sync_interval: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Document {
    input: DocumentInput,
    output: DocumentOutput,
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct DocumentInput {
    microphones: Option<Vec<String>>,
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct DocumentOutput {
    on_close_command: Option<Vec<String>>,
    dir: Option<PathBuf>,
    bitrate: Option<i64>,
    complexity: Option<i64>,
    sync_interval: Option<String>,
}

/// Setting names match in any letter case; an exact spelling wins over another.
fn fold_keys(table: toml::Table) -> toml::Table {
    let (exact, other): (Vec<_>, Vec<_>) = table
        .into_iter()
        .partition(|(key, _)| *key == key.to_lowercase());
    let mut folded = toml::Table::new();
    for (key, value) in exact.into_iter().chain(other) {
        let value = match value {
            toml::Value::Table(table) => toml::Value::Table(fold_keys(table)),
            value => value,
        };
        folded.entry(key.to_lowercase()).or_insert(value);
    }
    folded
}

impl Settings {
    pub fn defaults(paths: &Paths) -> Result<Self> {
        Ok(Self {
            input: Input {
                microphones: vec!["*".into()],
            },
            output: Output {
                on_close_command: Vec::new(),
                dir: paths.output()?,
                bitrate: 32000,
                complexity: 2,
                sync_interval: "5s".into(),
            },
        })
    }
    /// Overlay a TOML file on defaults. An absent implicit default is optional; an
    /// explicitly selected file must exist.
    pub fn load(paths: &Paths, path: Option<&Path>) -> Result<(Self, Option<PathBuf>)> {
        let mut settings = Self::defaults(paths)?;
        let file = paths.resolve_config(path)?;
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && path.is_none_or(|path| path.as_os_str().is_empty()) =>
            {
                return Ok((settings, None));
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("open configuration {}", file.display()));
            }
        };
        let document = toml::from_str::<toml::Table>(&text)
            .and_then(|table| fold_keys(table).try_into::<Document>())
            .map_err(|error| {
                let message = error.to_string();
                Error::Invalid(format!(
                    "read configuration {}: {}",
                    file.display(),
                    message.trim_end()
                ))
            })?;
        if let Some(microphones) = document.input.microphones {
            settings.input.microphones = microphones;
        }
        if let Some(command) = document.output.on_close_command {
            settings.output.on_close_command = command;
        }
        settings.apply(Overrides {
            output: document.output.dir,
            bitrate: document.output.bitrate,
            complexity: document.output.complexity,
            sync_interval: document.output.sync_interval,
        });
        Ok((settings, Some(file)))
    }
    pub fn apply(&mut self, overrides: Overrides) {
        if let Some(dir) = overrides.output {
            self.output.dir = dir;
        }
        if let Some(bitrate) = overrides.bitrate {
            self.output.bitrate = bitrate;
        }
        if let Some(complexity) = overrides.complexity {
            self.output.complexity = complexity;
        }
        if let Some(interval) = overrides.sync_interval {
            self.output.sync_interval = interval;
        }
    }
    pub fn validate(&self) -> Result<Duration> {
        validate_command(&self.output.on_close_command)?;
        let interval = parse_interval(&self.output.sync_interval)?;
        if self.output.dir.as_os_str().is_empty()
            || !(6000..=128000).contains(&self.output.bitrate)
            || !(0..=10).contains(&self.output.complexity)
        {
            return Err(Error::Invalid("output.dir is required; output.bitrate must be 6000..128000 and output.complexity 0..10".into()));
        }
        Preferences::parse(&self.input.microphones)?;
        Ok(interval)
    }
    fn document(&self) -> Result<String> {
        let microphones = self
            .input
            .microphones
            .iter()
            .map(|value| toml_string(value))
            .collect::<Vec<_>>()
            .join(", ");
        let command = self
            .output
            .on_close_command
            .iter()
            .map(|value| toml_string(value))
            .collect::<Vec<_>>()
            .join(", ");
        let dir = self.output.dir.to_str().ok_or_else(|| {
            Error::Invalid("the recording directory must be valid UTF-8 to save it".into())
        })?;
        Ok(format!(
            "[input]\nmicrophones = [{microphones}]\n\n[output]\non_close_command = [{command}]\ndir = {}\nbitrate = {}\ncomplexity = {}\nsync_interval = {}\n",
            toml_string(dir),
            self.output.bitrate,
            self.output.complexity,
            toml_string(&self.output.sync_interval),
        ))
    }
    /// Write defaults without replacing an existing configuration.
    pub fn create(paths: &Paths, path: Option<&Path>) -> Result<PathBuf> {
        let path = paths.resolve_config(path)?;
        let text = Self::defaults(paths)?.document()?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(
                path.parent()
                    .ok_or_else(|| Error::Invalid("configuration has no parent".into()))?,
            )
            .context("create configuration directory")?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .with_context(|| format!("create configuration {}", path.display()))?;
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .with_context(|| format!("write configuration {}", path.display()))?;
        Ok(path)
    }
}

fn toml_string(value: &str) -> String {
    if value.contains('\'') || value.chars().any(char::is_control) {
        toml::Value::String(value.into()).to_string()
    } else {
        format!("'{value}'")
    }
}

/// Accept an optional executable and literal argument array.
pub fn validate_command(command: &[String]) -> Result<()> {
    if command.first().is_some_and(|name| name.trim().is_empty()) {
        return Err(Error::Invalid(
            "output.on_close_command requires a nonempty executable".into(),
        ));
    }
    if command.iter().any(|argument| argument.contains('\0')) {
        return Err(Error::Invalid(
            "output.on_close_command cannot contain NUL bytes".into(),
        ));
    }
    Ok(())
}

pub fn parse_interval(value: &str) -> Result<Duration> {
    static GRAMMAR: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\A\+?(?:(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:ns|us|µs|μs|ms|s|m|h))+\z")
            .expect("duration grammar")
    });
    static PARSER: LazyLock<CustomDurationParser<'static>> = LazyLock::new(|| {
        CustomDurationParser::builder()
            .time_units(&[
                CustomTimeUnit::with_default(TimeUnit::NanoSecond, &["ns"]),
                CustomTimeUnit::with_default(TimeUnit::MicroSecond, &["us", "µs", "μs"]),
                CustomTimeUnit::with_default(TimeUnit::MilliSecond, &["ms"]),
                CustomTimeUnit::with_default(TimeUnit::Second, &["s"]),
                CustomTimeUnit::with_default(TimeUnit::Minute, &["m"]),
                CustomTimeUnit::with_default(TimeUnit::Hour, &["h"]),
            ])
            .disable_exponent()
            .disable_infinity()
            .parse_multiple(None)
            .build()
    });
    let invalid = || {
        Error::Invalid(format!(
            "output.sync_interval must be a positive duration: {}",
            crate::display::quote(value)
        ))
    };
    if !GRAMMAR.is_match(value) {
        return Err(invalid());
    }
    let duration: Duration = PARSER
        .parse(value)
        .map_err(|_| invalid())?
        .try_into()
        .map_err(|_| invalid())?;
    if duration.is_zero() || duration.as_nanos() > i64::MAX as u128 {
        return Err(invalid());
    }
    Ok(duration)
}

/// An absolute path with `.` and `..` segments and trailing separators resolved
/// lexically, so every saved and displayed form of a path is the same.
pub fn absolute(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    let mut clean = PathBuf::new();
    for component in std::path::absolute(path)?.components() {
        if component == std::path::Component::ParentDir {
            clean.pop();
        } else {
            clean.push(component);
        }
    }
    Ok(clean)
}
