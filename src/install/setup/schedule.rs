use super::files::{Change, read, safe_path};
use anyhow::{Context, Result, ensure};
use std::{env, path::Path, process::Command};

const LABEL: &str = "io.github.pymodel.marshal";
const PLIST: &str = "Library/LaunchAgents/io.github.pymodel.marshal.plist";
const SERVICE: &str = ".config/systemd/user/marshal-report.service";
const TIMER: &str = ".config/systemd/user/marshal-report.timer";

fn units(mac: bool, bin: &str) -> Result<Vec<(&'static str, String)>> {
    ensure!(!bin.chars().any(char::is_control), "Invalid binary path");
    if mac {
        let xml = bin
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        Ok(vec![(
            PLIST,
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{LABEL}</string>
<key>ProgramArguments</key><array><string>{xml}</string><string>setup</string><string>--refresh</string></array>
<key>StartInterval</key><integer>86400</integer>
</dict></plist>
"#
            ),
        )])
    } else {
        let path = bin
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
            .replace('$', "$$");
        Ok(vec![(SERVICE,format!("[Unit]\nDescription=Update Marshal report rules\n[Service]\nType=oneshot\nExecStart=\"{path}\" setup --refresh\n")),
        (TIMER,"[Unit]\nDescription=Daily Marshal report refresh\n[Timer]\nOnCalendar=daily\nPersistent=true\n[Install]\nWantedBy=timers.target\n".into())])
    }
}

pub(super) fn plan(home: &Path, enable: bool, changes: &mut Vec<Change>) -> Result<()> {
    ensure!(
        !enable || cfg!(any(target_os = "macos", target_os = "linux")),
        "Use --offline on this platform"
    );
    let exe = env::current_exe()?;
    for (path, text) in units(
        cfg!(target_os = "macos"),
        exe.to_str().context("Expected UTF-8 binary path")?,
    )? {
        let before = read(&safe_path(home, path)?)?;
        ensure!(
            before.as_ref().is_none_or(|old| old == text.as_bytes()),
            "Unmanaged or changed scheduler file: {path}"
        );
        let after = enable.then(|| text.into_bytes());
        if before != after {
            changes.push(Change {
                path: path.into(),
                before,
                after,
            });
        }
    }
    Ok(())
}

fn execute(program: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(program).args(args).status()?;
    ensure!(status.success(), "{program} {args:?} exited with {status}");
    Ok(())
}

pub(super) fn activate(home: &Path, enable: bool) -> Result<()> {
    if cfg!(target_os = "macos") {
        let id = Command::new("id").arg("-u").output()?;
        ensure!(id.status.success(), "Cannot identify user");
        let domain = format!(
            "gui/{}",
            std::str::from_utf8(&id.stdout)?.trim().parse::<u32>()?
        );
        if enable {
            execute(
                "launchctl",
                &[
                    "bootstrap",
                    &domain,
                    home.join(PLIST).to_str().context("Invalid path")?,
                ],
            )
        } else {
            execute("launchctl", &["bootout", &format!("{domain}/{LABEL}")])
        }
    } else {
        execute("systemctl", &["--user", "daemon-reload"])?;
        execute(
            "systemctl",
            &[
                "--user",
                if enable { "enable" } else { "disable" },
                "--now",
                "marshal-report.timer",
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn executable_is_one_argument() {
        assert!(
            units(true, "/tmp/a & b").unwrap()[0]
                .1
                .contains("a &amp; b</string>")
        );
        assert!(
            units(false, "/tmp/a $b%").unwrap()[0]
                .1
                .contains("\"/tmp/a $$b%%\" setup --refresh")
        );
        assert!(units(true, "/tmp/\n").is_err());
    }
}
