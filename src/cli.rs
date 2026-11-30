use cli_command_kit::{
    HelpOptions, Mode, Spec, TechCatalog, TechInfo, TreeOptions,
    clap::{
        Arg, ArgAction, Command,
        builder::{OsStringValueParser, TypedValueParser},
    },
};
use std::path::PathBuf;

fn spec(name: &str, description: &str) -> Spec {
    Spec {
        name: name.into(),
        description: description.into(),
    }
}
fn catalog() -> TechCatalog {
    let start = TechInfo {
        env: vec![
            spec(
                "XDG_DATA_HOME",
                "Absolute directory for user data; defaults to ~/.local/share",
            ),
            spec(
                "XDG_CONFIG_HOME",
                "Absolute directory for configuration; defaults to ~/.config",
            ),
            spec("AGENT", "Set to 1, true, or yes for compact command output"),
            spec(
                "NO_COLOR",
                "Any nonempty value disables colors in recording logs",
            ),
            spec("TERM", "Set to dumb to disable colors in recording logs"),
            spec(
                ambient_recorder::service_info::ENVIRONMENT,
                "Unix socket for reporting live service version and recording paths; set by service installation",
            ),
        ],
        metadata: [
            ("output", "mono Ogg Opus"),
            ("platform", "macOS 14.2+"),
            ("writes", "recordings and diagnostic logs"),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .into(),
        ..Default::default()
    };
    [("ambient-recorder recording start".to_owned(), start)].into()
}
pub fn help_options(mode: Mode) -> HelpOptions {
    HelpOptions {
        catalog: catalog(),
        disable_completion: true,
        skill: Some(
            cli_command_kit::SkillSource::new("alexgorbatchev/ambient-recorder-cli", "main")
                .expect("the fixed skill source names a GitHub repository"),
        ),
        tree: TreeOptions {
            terminal_width: Some(match cli_command_kit::terminal_width() {
                0 => 80,
                w => w,
            }),
            hide_generated_commands: mode == Mode::Human,
            ..Default::default()
        },
        ..Default::default()
    }
}
fn cmd(name: &'static str, about: &'static str) -> Command {
    Command::new(name).about(about).args_override_self(true)
}
fn boolean(value: &str) -> Result<bool, String> {
    match value {
        "1" | "t" | "T" | "true" | "TRUE" | "True" => Ok(true),
        "0" | "f" | "F" | "false" | "FALSE" | "False" => Ok(false),
        _ => Err("expected true or false".into()),
    }
}
fn flag(name: &'static str, about: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .action(ArgAction::SetTrue)
        .value_parser(boolean)
        .num_args(0..=1)
        .require_equals(true)
        .default_missing_value("true")
        .hide_default_value(true)
        .help(about)
}
/// A flag whose value may start with a hyphen, as a path or a negative number does.
fn value(name: &'static str, about: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .allow_hyphen_values(true)
        .help(about)
}
fn path(name: &'static str, about: &'static str) -> Arg {
    value(name, about)
        .default_value("")
        .hide_default_value(true)
        .value_parser(OsStringValueParser::new().map(PathBuf::from))
}
/// Integers accept an optional base prefix and digit separators; settings
/// validation applies their range.
fn integer(text: &str) -> Result<i64, String> {
    let (sign, digits) = match text.as_bytes().first() {
        Some(b'-') => ("-", &text[1..]),
        Some(b'+') => ("", &text[1..]),
        _ => ("", text),
    };
    let lower = digits.to_ascii_lowercase();
    let (radix, body) = if let Some(body) = lower.strip_prefix("0x") {
        (16, body)
    } else if let Some(body) = lower.strip_prefix("0b") {
        (2, body)
    } else if let Some(body) = lower.strip_prefix("0o") {
        (8, body)
    } else if lower.len() > 1 && lower.starts_with('0') {
        (8, &lower[1..])
    } else {
        (10, lower.as_str())
    };
    if body.starts_with(['+', '-']) || body.ends_with('_') || body.contains("__") {
        return Err("invalid syntax".into());
    }
    i64::from_str_radix(&format!("{sign}{}", body.replace('_', "")), radix)
        .map_err(|error| error.to_string())
}
fn integer_value(name: &'static str, default: &'static str, about: &'static str) -> Arg {
    value(name, about)
        .default_value(default)
        .value_parser(integer)
}
pub fn command(mode: Mode) -> Command {
    let root = cmd(
        "ambient-recorder",
        "Record microphone and computer playback locally",
    )
    .disable_version_flag(true)
    .version(crate::VERSION)
    .arg(flag("version", "Print only the raw version").short('v'))
    .arg(
        path(
            "config",
            "TOML configuration file (defaults to XDG configuration/ambient-recorder/config.toml)",
        )
        .global(true),
    )
    .subcommand(
        cmd("config", "Manage recorder configuration")
            .subcommand(cmd(
                "init",
                "Create a default TOML configuration without replacing an existing file",
            ))
            .subcommand(cmd(
                "print-file",
                "Print the path of the existing configuration file",
            )),
    )
    .subcommand(
        cmd("microphone", "Inspect microphone inputs").subcommand(cmd(
            "list",
            "List available microphones and identifiers for preferences",
        )),
    )
    .subcommand(
        cmd("recording", "Capture microphone and computer playback")
            .subcommand(
                cmd("start", "Record continuously until interrupted")
                    .arg(path(
                        "output",
                        "Recording directory (defaults to XDG user data/ambient-recorder)",
                    ))
                    .arg(integer_value(
                        "bitrate",
                        "32000",
                        "Opus bitrate per source file in bits per second (6000..128000)",
                    ))
                    .arg(integer_value(
                        "complexity",
                        "2",
                        "Opus complexity (0..10; higher uses more CPU)",
                    ))
                    .arg(
                        value(
                            "sync-interval",
                            "Interval between storage synchronization attempts",
                        )
                        .default_value("5s")
                        .value_parser(ambient_recorder::config::parse_interval),
                    ),
            )
            .subcommand(cmd("print-dir", "Print the configured recording directory"))
            .subcommand(
                cmd(
                    "print-file",
                    "Print paths of open source recordings, one per line",
                )
                .arg(path(
                    "output",
                    "Recording directory to inspect (defaults to configured output directory)",
                )),
            ),
    )
    .subcommand(
        cmd(
            "service",
            "Manage background recording and startup at login",
        )
        .subcommand(
            cmd(
                "print",
                "Print a macOS configuration that restarts recording after exit",
            )
            .arg(path(
                "output",
                "Recording directory (defaults to configured output directory)",
            )),
        )
        .subcommand(
            cmd(
                "install",
                "Install startup at login and request recording now",
            )
            .arg(path(
                "output",
                "Recording directory (defaults to configured output directory)",
            )),
        )
        .subcommand(cmd(
            "start",
            "Enable startup at login and request recording now",
        ))
        .subcommand(cmd(
            "stop",
            "Stop background recording and disable startup at login",
        ))
        .subcommand(cmd(
            "restart",
            "Restart background recording to read configuration changes",
        ))
        .subcommand(cmd(
            "uninstall",
            "Stop background recording and remove startup at login",
        ))
        .subcommand(
            cmd(
                "status",
                "Show background service state, versions and recording paths",
            )
            .arg(flag(
                "details",
                "Include the native macOS service diagnostic report",
            )),
        ),
    )
    .subcommand(["bash", "fish", "powershell", "zsh"].into_iter().fold(
        // Human help lists only domain commands; completion stays available by name.
        cmd("completion", "Print shell completion scripts").hide(mode == Mode::Human),
        |c, s| {
            c.subcommand(
                cmd(s, "Print a completion script")
                    .arg(flag("no-descriptions", "Omit completion descriptions")),
            )
        },
    ));
    cli_command_kit::setup(root, mode, &help_options(mode))
        .expect("valid ambient-recorder command tree")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_accept_base_prefixes_and_separators() {
        for (text, value) in [
            ("32000", 32000),
            ("+7", 7),
            ("-1", -1),
            ("0", 0),
            ("0x7D00", 32000),
            ("0b11", 3),
            ("0o17", 15),
            ("017", 15),
            ("32_000", 32000),
        ] {
            assert_eq!(integer(text), Ok(value), "{text}");
        }
        for text in [
            "",
            "-",
            "abc",
            "1.5",
            "--1",
            "1__0",
            "1_",
            "08",
            "99999999999999999999",
        ] {
            assert!(integer(text).is_err(), "{text}");
        }
    }

    #[test]
    fn boolean_flags_accept_every_documented_spelling() {
        for text in ["1", "t", "T", "true", "TRUE", "True"] {
            assert_eq!(boolean(text), Ok(true));
        }
        for text in ["0", "f", "F", "false", "FALSE", "False"] {
            assert_eq!(boolean(text), Ok(false));
        }
        assert!(boolean("maybe").is_err());
    }
}
