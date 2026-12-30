//! Default reporting profile. Refresh only the published skill, never executable code.
mod schedule;
use super::{
    content::{Overlay, Plan, State},
    files, routes,
};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use std::{env, fs, path::PathBuf, process::Command};

const HOSTS: [&str; 6] = ["agy", "codex", "claude", "pi", "omp", "opencode"];
const SKILL: &str = include_str!("../../skills/marshal-report/SKILL.md");
const AGY: &str = ".gemini/config/plugins/marshal";
const FLAG: &str = ".gemini/antigravity-cli/.marshal-always";

pub(super) fn destination(agent: &str) -> Option<&'static str> {
    match agent {
        "agy" => Some(AGY),
        "pi" => Some(".pi/agent/AGENTS.md"),
        "omp" => Some(".omp/agent/AGENTS.md"),
        "codex" | "claude" | "opencode" => routes::route(agent, "user", "always-on"),
        _ => None,
    }
}

pub(super) fn package(skill: &str) -> Vec<(String, Vec<u8>)> {
    macro_rules! asset {
        ($file:literal) => {
            ($file, include_str!(concat!("../../", $file)))
        };
    }
    let mut files: Vec<_> = [
        asset!("plugin.json"),
        asset!("hooks.json"),
        asset!("hooks/agy-always-on.mjs"),
        asset!("skills/marshal/SKILL.md"),
        asset!("docs/brand/marks/marshal-mark-color.svg"),
        asset!("LICENSE"),
        ("skills/marshal-report/SKILL.md", skill),
    ]
    .into_iter()
    .map(|(path, text)| (format!("{AGY}/{path}"), text.as_bytes().to_vec()))
    .collect();
    files.push((FLAG.to_owned(), Vec::new()));
    files
}

pub(super) fn instructions(skill: &str) -> Result<&str> {
    let body = skill
        .strip_prefix("---\nname: marshal-report\n")
        .and_then(|text| text.split_once("\n---\n"))
        .context("Invalid report skill metadata")?
        .1
        .trim_start();
    ensure!(
        body.starts_with("## User-facing reports\n")
            && body.len() >= 500
            && body.contains("marshal report --stream")
            && body.ends_with('\n')
            && !body.contains("<!-- marshal:managed:")
            && !body.chars().any(|c| c.is_control() && c != '\n'),
        "Invalid report instructions"
    );
    Ok(body)
}

fn download() -> Result<String> {
    let repo = env!("CARGO_PKG_REPOSITORY")
        .strip_prefix("https://github.com/")
        .context("Missing GitHub repository")?;
    let url =
        format!("https://raw.githubusercontent.com/{repo}/main/skills/marshal-report/SKILL.md");
    let output = Command::new("curl")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--max-time",
            "30",
            "--max-filesize",
            "65536",
            &url,
        ])
        .output()?;
    ensure!(
        output.status.success(),
        "Rule download failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    ensure!(output.stdout.len() <= 65536, "Oversized skill");
    Ok(String::from_utf8(output.stdout)?)
}

#[derive(Parser)]
#[command(
    name = "marshal setup",
    about = "Enable compact reports for AGY, Codex, Claude Code, Pi, OMP and OpenCode in your home directory"
)]
struct Options {
    /// Use bundled rules without scheduling background downloads.
    #[arg(long,conflicts_with_all=["refresh","uninstall"])]
    offline: bool,
    /// Download the latest report skill for an existing installation.
    #[arg(long, conflicts_with = "uninstall")]
    refresh: bool,
    /// Remove managed rules and the update schedule.
    #[arg(long)]
    uninstall: bool,
    /// Preview file changes without writing or starting a scheduler.
    #[arg(long)]
    preview: bool,
}

pub(crate) fn run(args: &[String]) -> Result<i32> {
    let opts = Options::parse_from(
        std::iter::once("marshal setup").chain(args.iter().map(String::as_str)),
    );
    let home = PathBuf::from(env::var_os("HOME").context("HOME required")?);
    ensure!(
        home.is_absolute() && home.parent().is_some() && home.is_dir(),
        "Expected an absolute user home"
    );
    let _guard = files::Lock::acquire(&home, !opts.preview)?;
    let mut state = State::load(&home, "user")?;
    let action = if opts.uninstall {
        "uninstall"
    } else if opts.refresh {
        "update"
    } else {
        "install"
    };
    if opts.uninstall && HOSTS.iter().all(|agent| !state.agents.contains_key(*agent)) {
        println!("No managed report profile found.");
        return Ok(0);
    }
    let selected = HOSTS.map(str::to_string);
    for agent in HOSTS {
        let custom = routes::custom_location(agent);
        ensure!(
            custom.is_empty() || opts.uninstall,
            "Custom location for {agent}: {custom}. Use the standard home for setup."
        );
        let mode = state.agents.get(agent).map(String::as_str);
        ensure!(
            mode == Some("report") || (mode.is_none() && action == "install"),
            "Conflicting or absent installation for {agent}"
        );
    }
    let skill = if opts.refresh {
        download()?
    } else {
        SKILL.into()
    };
    instructions(&skill)?;
    let source = tempfile::tempdir()?;
    fs::write(source.path().join("SKILL.md"), skill)?;
    let mut changes = Vec::new();
    let plan = Plan {
        root: &home,
        source: source.path(),
        scope: "user",
        action,
        selected: &selected,
        overlay: &Overlay::new(),
    };
    for host in HOSTS {
        let (next, ops) = plan
            .prepare(&state, host, "report")
            .with_context(|| format!("Cannot {action} {host}"))?;
        state = next;
        changes.extend(ops);
    }
    let profile_changes = changes.len();
    if !opts.refresh {
        schedule::plan(&home, !opts.offline && !opts.uninstall, &mut changes)?;
    }
    let scheduler_changed = changes.len() > profile_changes;
    if changes.is_empty() {
        println!("Marshal reports are current.");
        return Ok(0);
    }
    for change in &changes {
        println!("{} {}", change.verb(), change.path);
    }
    if !opts.preview {
        state.with_manifest(&home, &mut changes)?;

        let enable = !opts.offline && !opts.uninstall;
        if scheduler_changed && !enable {
            schedule::activate(&home, false)?;
        }
        if let Err(err) = files::commit(&home, &changes) {
            if scheduler_changed && !enable {
                schedule::activate(&home, true)?;
            }
            return Err(err);
        }
        if scheduler_changed
            && enable
            && let Err(err) = schedule::activate(&home, true)
        {
            for op in changes.iter_mut().rev() {
                std::mem::swap(&mut op.before, &mut op.after);
            }
            changes.reverse();
            files::commit(&home, &changes)
                .context("Failed to roll back setup after scheduler error")?;
            return Err(err.context(
                "Could not activate daily updates. Use marshal setup --offline for bundled rules.",
            ));
        }
    }
    Ok(0)
}
