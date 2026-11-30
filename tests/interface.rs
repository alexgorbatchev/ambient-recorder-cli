use ambient_recorder_cli::{cli, prepare};
use cli_command_kit::Mode;
use std::{
    io::{self, Write},
    process::Command,
};
struct Broken;
impl Write for Broken {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("closed output"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[test]
fn offline_metadata_validates_all_help_paths_and_verbatim_skill() {
    fn visit(c: &cli_command_kit::clap::Command, path: Vec<String>, paths: &mut Vec<Vec<String>>) {
        paths.push(path.clone());
        for child in c.get_subcommands() {
            let mut p = path.clone();
            p.push(child.get_name().into());
            visit(child, p, paths)
        }
    }
    for mode in [Mode::Human, Mode::Agent] {
        let mut root = cli::command(mode);
        root.build();
        let mut paths = Vec::new();
        visit(&root, vec!["ambient-recorder".into()], &mut paths);
        for mut path in paths {
            if !path.iter().any(|s| s == "help") {
                path.push("--help".into());
            }
            let mut out = Vec::new();
            assert!(
                prepare(path.clone(), mode, &mut out).unwrap().is_none(),
                "{path:?}"
            );
            let text = String::from_utf8(out).unwrap();
            if mode == Mode::Agent {
                assert!(
                    text.starts_with("ALERT: Agents must read `AGENT=1 ambient-recorder skill`"),
                    "{path:?}: {text}"
                );
            }
            assert!(text.to_lowercase().contains("usage:"), "{path:?}");
        }
        for args in [
            vec!["ambient-recorder"],
            vec!["ambient-recorder", "recording"],
            vec!["ambient-recorder", "help", "service"],
        ] {
            assert!(prepare(args, mode, &mut Vec::new()).unwrap().is_none());
        }
        let mut skill = Vec::new();
        assert!(
            prepare(["ambient-recorder", "skill"], mode, &mut skill)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            String::from_utf8(skill).unwrap(),
            "Install the ambient-recorder skill using the Skills CLI:\n\n  npx skills add alexgorbatchev/ambient-recorder-cli --skill ambient-recorder\n\nSkill:\n\n  https://github.com/alexgorbatchev/ambient-recorder-cli/tree/main/skills/ambient-recorder\n"
        );
        let mut out = Vec::new();
        assert!(
            prepare(["ambient-recorder", "--version"], mode, &mut out)
                .unwrap()
                .is_none()
        );
        assert_eq!(out, b"1.6.0\n");
        for args in [
            vec!["ambient-recorder", "skill", "extra"],
            vec!["ambient-recorder", "recording", "start", "extra"],
            vec![
                "ambient-recorder",
                "recording",
                "start",
                "--bitrate",
                "many",
            ],
            vec![
                "ambient-recorder",
                "recording",
                "start",
                "--sync-interval",
                "0s",
            ],
            vec!["ambient-recorder", "missing"],
        ] {
            assert!(prepare(args, mode, &mut Vec::new()).is_err());
        }
        assert!(prepare(["ambient-recorder", "skill"], mode, &mut Broken).is_err());
        assert!(prepare(["ambient-recorder", "--help"], mode, &mut Broken).is_err());
        assert!(prepare(["ambient-recorder", "--version"], mode, &mut Broken).is_err());
    }
}
#[test]
fn skill_documents_the_built_command_tree() {
    let missing = cli_command_kit::skill_omissions(
        &cli::command(Mode::Agent),
        &cli::help_options(Mode::Agent),
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/skills/ambient-recorder/SKILL.md"
        ))
        .unwrap(),
    );
    assert!(missing.is_empty(), "{missing:?}");
}
#[test]
fn executable_metadata_needs_no_configuration_and_errors_are_printed_once() {
    for args in [
        vec!["--version"],
        vec!["--help"],
        vec!["skill"],
        vec!["recording"],
        vec!["help", "service", "status"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_ambient-recorder"))
            .args(args)
            .env("XDG_CONFIG_HOME", "relative-invalid")
            .env("AGENT", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty());
        assert!(!out.stdout.is_empty());
    }
    for args in [vec!["unknown"], vec!["config", "print-file"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_ambient-recorder"))
            .args(args)
            .env("XDG_CONFIG_HOME", "relative-invalid")
            .env("AGENT", "1")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        assert_eq!(
            String::from_utf8_lossy(&out.stderr).matches("ERR:").count(),
            1
        );
    }
    for args in [
        vec!["completion", "fish"],
        vec!["completion", "zsh", "--no-descriptions"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_ambient-recorder"))
            .args(args)
            .env("XDG_CONFIG_HOME", "relative-invalid")
            .env("AGENT", "0")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty());
    }
    let temp = tempfile::tempdir().unwrap();
    for mode in ["0", "1"] {
        let out = Command::new(env!("CARGO_BIN_EXE_ambient-recorder"))
            .args(["recording", "print-dir"])
            .env("XDG_CONFIG_HOME", temp.path().join("config"))
            .env("XDG_DATA_HOME", temp.path().join("data"))
            .env("AGENT", mode)
            .env("NO_COLOR", "1")
            .env("TERM", "dumb")
            .env("AMBIENT_RECORDER_SERVICE_SOCKET", "")
            .output()
            .unwrap();
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("/data/ambient-recorder"));
        assert!(out.stderr.is_empty());
        let out = Command::new(env!("CARGO_BIN_EXE_ambient-recorder"))
            .args(["config", "print-file"])
            .env("XDG_CONFIG_HOME", temp.path().join("missing"))
            .env("AGENT", mode)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(text.starts_with(if mode == "1" { "ERR:" } else { "[ERROR]" }));
    }
}

#[test]
fn skill_install_help_and_existing_completion_work() {
    let binary = env!("CARGO_BIN_EXE_ambient-recorder");
    let install = std::process::Command::new(binary)
        .env("AGENT", "0")
        .args(["skill", "install", "--help"])
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    assert!(String::from_utf8(install.stdout).unwrap().contains("<dir>"));

    let parent = std::path::Path::new(binary).parent().unwrap();
    let collision = std::process::Command::new(binary)
        .env("AGENT", "0")
        .args(["skill", "install"])
        .arg(parent)
        .output()
        .unwrap();
    assert!(!collision.status.success());
    let diagnostics = [collision.stdout, collision.stderr].concat();
    assert!(
        String::from_utf8(diagnostics)
            .unwrap()
            .contains("skill destination already exists")
    );

    let completion = std::process::Command::new(binary)
        .env("AGENT", "0")
        .args(["completion", "bash"])
        .output()
        .unwrap();
    assert!(
        completion.status.success(),
        "{}",
        String::from_utf8_lossy(&completion.stderr)
    );
    assert!(
        String::from_utf8(completion.stdout)
            .unwrap()
            .contains("complete ")
    );
}

/// The executable with no inherited environment except coverage collection.
fn bare(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ambient-recorder"));
    command.args(args).env_clear();
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    command
}
fn isolated(home: &std::path::Path, env: &[(&str, &str)], args: &[&str]) -> std::process::Output {
    bare(args)
        .env("HOME", home)
        .envs(env.iter().copied())
        .current_dir(home)
        .output()
        .unwrap()
}

#[test]
fn repeated_flags_and_range_errors_follow_settings_validation() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = isolated(home.path(), &[], args);
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap() + &String::from_utf8(out.stderr).unwrap(),
        )
    };
    std::fs::write(home.path().join("last.toml"), "output.dir = '/last'").unwrap();
    assert_eq!(
        run(&[
            "--config",
            "missing.toml",
            "--config",
            "last.toml",
            "recording",
            "print-dir"
        ]),
        (Some(0), "/last\n".into())
    );
    let (code, text) = run(&[
        "recording",
        "print-file",
        "--output",
        "/a",
        "--output",
        "/missing-b",
    ]);
    assert_eq!(code, Some(1));
    assert_eq!(
        text,
        "[ERROR] inspect recording in \"/missing-b\": no recording files are currently open\n"
    );
    for flags in [
        ["--bitrate", "5999"],
        ["--bitrate", "-1"],
        ["--complexity", "11"],
        ["--output", ""],
    ] {
        let (code, text) = run(&["recording", "start", flags[0], flags[1]]);
        assert_eq!(code, Some(1));
        assert!(
            text.starts_with("[ERROR] output.dir is required; output.bitrate must be 6000..128000"),
            "{text}"
        );
    }
    let (code, text) = run(&["recording", "start", "--sync-interval", "-5s"]);
    assert_eq!(code, Some(1));
    assert!(
        text.contains("must be a positive duration: \"-5s\""),
        "{text}"
    );
}

#[test]
fn unusable_locations_fail_only_the_commands_that_need_them() {
    let home = tempfile::tempdir().unwrap();
    let text = |out: std::process::Output| String::from_utf8(out.stderr).unwrap();
    let out = isolated(
        home.path(),
        &[("XDG_DATA_HOME", "relative")],
        &["config", "print-file"],
    );
    assert!(text(out).contains("inspect configuration \"~/.config/ambient-recorder/config.toml\""));
    let out = isolated(
        home.path(),
        &[("XDG_DATA_HOME", "relative")],
        &["recording", "print-dir"],
    );
    assert_eq!(
        text(out),
        "[ERROR] XDG_DATA_HOME must be an absolute path: \"relative\"\n"
    );
    for args in [["service", "status"], ["recording", "print-dir"]] {
        let out = bare(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(text(out).contains("$HOME is not defined"));
    }
}

#[test]
fn human_help_lists_domain_commands_and_agent_help_lists_everything() {
    let help = |mode| {
        let mut out = Vec::new();
        prepare(["ambient-recorder", "--help"], mode, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    };
    let human = help(Mode::Human);
    assert!(human.contains("print-file") && human.contains("uninstall"));
    for generated in ["completion", "skill"] {
        assert!(!human.contains(generated), "{human}");
        assert!(help(Mode::Agent).contains(generated));
    }
}
