use crate::{Result, VERSION};
use ambient_recorder::{
    display::{fold, fold_lines, fold_text, quote},
    launchd::{Agent, ServiceStatus},
    microphone::Device,
};
use cli_command_kit::Mode;
use std::{io::Write, path::Path};
use tabled::{
    builder::Builder,
    settings::{Padding, Style},
};
pub(super) fn microphones(out: &mut dyn Write, devices: &[Device], mode: Mode) -> Result<()> {
    if devices.is_empty() {
        writeln!(out, "No microphones available")?;
    }
    for d in devices {
        if mode == Mode::Agent {
            writeln!(
                out,
                "name={} uid={} device_id={} default={} transport={} type={} manufacturer={} model={}",
                quote(&d.name),
                quote(&d.uid),
                d.id,
                d.default,
                quote(&d.transport),
                quote(&d.terminal),
                quote(&d.manufacturer),
                quote(&d.model)
            )?;
        } else {
            writeln!(
                out,
                "{}{}\n  Connection: {}\n  Input type: {}",
                quote(&d.name),
                if d.default { " [system default]" } else { "" },
                d.transport,
                d.terminal
            )?;
            for (label, value) in [("Manufacturer", &d.manufacturer), ("Model", &d.model)] {
                if !value.is_empty() {
                    writeln!(out, "  {label}: {value}")?;
                }
            }
            if !d.uid.is_empty() {
                writeln!(out, "  Preference: {}", quote(&format!("uid:{}", d.uid)))?;
            }
            writeln!(out)?;
        }
    }
    Ok(())
}
pub(super) fn service_result(
    out: &mut dyn Write,
    action: &str,
    agent: &Agent,
    mode: Mode,
    home: &Path,
) -> Result<()> {
    let path = fold(&agent.plist.display().to_string(), home);
    if mode == Mode::Agent {
        writeln!(out, "service={action} plist={}", quote(&path))?;
    } else {
        let message = match action {
            "install" => "Service installed. Starts at login; recording launch requested.",
            "start" => "Service enabled at login; recording launch requested.",
            "stop" => "Service stopped. Startup at login disabled.",
            "restart" => "Service restarted. Startup at login enabled; recording launch requested.",
            "uninstall" => "Service uninstalled. Recordings and configuration retained.",
            _ => unreachable!("parsed service action"),
        };
        writeln!(out, "{message}\nService file: {path}")?;
    }
    Ok(())
}
pub(super) fn status(
    out: &mut dyn Write,
    status: &ServiceStatus,
    agent: &Agent,
    mode: Mode,
    home: &Path,
    details: bool,
) -> Result<()> {
    let s = status;
    let plist = fold(&agent.plist.display().to_string(), home);
    let output = fold(&s.paths.output, home);
    let config = fold(&s.paths.config, home);
    let current = fold_lines(&s.paths.current, home);
    let mic = s.microphone.clone();
    let version = s.service_version.clone();
    if mode == Mode::Agent {
        writeln!(
            out,
            "installed={} loaded={} cli_version={} service_version={} plist={} output_dir={} config_path={} current_files={} paths_source={} microphone={}",
            s.installed,
            s.loaded,
            quote(VERSION),
            quote(&version),
            quote(&plist),
            quote(&output),
            quote(&config),
            quote(&current),
            quote(&s.paths.source),
            quote(&mic)
        )?;
    } else {
        let saved = if s.paths.source == "saved" {
            " (saved)"
        } else {
            ""
        };
        let rows = vec![
            ("Installed".into(), s.installed.to_string()),
            ("Loaded by macOS".into(), s.loaded.to_string()),
            ("CLI version".into(), VERSION.into()),
            ("Running service version".into(), version),
            ("Service file".into(), plist),
            (format!("Recording directory{saved}"), output),
            (format!("Configuration file{saved}"), config),
            ("Current recording files".into(), current),
            ("Current microphone".into(), mic),
        ];
        let mut b = Builder::default();
        for (a, bv) in rows {
            b.push_record([a, bv]);
        }
        let mut table = b.build();
        table.with(Style::empty()).with(Padding::new(0, 2, 0, 0));
        for line in table.to_string().lines() {
            writeln!(out, "{}", line.trim_end())?;
        }
    }
    if details && s.loaded {
        let mut remaining = s.diagnostics.as_slice();
        while !remaining.is_empty() {
            match std::str::from_utf8(remaining) {
                Ok(text) => {
                    out.write_all(fold_text(text, home).as_bytes())?;
                    break;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    out.write_all(
                        fold_text(
                            std::str::from_utf8(&remaining[..valid])
                                .expect("validated UTF-8 prefix"),
                            home,
                        )
                        .as_bytes(),
                    )?;
                    let end = valid + error.error_len().unwrap_or(remaining.len() - valid);
                    out.write_all(&remaining[valid..end])?;
                    remaining = &remaining[end..];
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/output.rs"]
mod tests;
