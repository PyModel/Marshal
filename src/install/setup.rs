//! Default reporting profile. Refresh only the published skill, never executable code.
mod hosts;
mod schedule;
use super::{
    content::{Overlay, Plan, State},
    files, routes,
};
use anyhow::{Context, Result, ensure};
use clap::{Parser, ValueEnum};
use std::{
    env, fs,
    io::{self, BufRead, IsTerminal, Write},
    path::PathBuf,
    process::Command,
};

const SKILL: &str = include_str!("../../skills/marshal-report/SKILL.md");
const AGY: &str = ".gemini/config/plugins/marshal";
/// AGY loads the rules while this file exists. The user deletes it to turn them off.
pub(super) const FLAG: &str = ".gemini/antigravity-cli/.marshal-always";
/// The line of the skill that names the default reply mode.
const CONCISE: &str = "\nDefault mode: concise.\n";
const VERBOSE: &str = "\nDefault mode: verbose.\n";
/// The heading that starts the rules an agent reads on demand. A concise session loads only
/// the text before it, so every session pays for the short part alone.
const ON_DEMAND: &str = "\n## On-demand rules\n";

/// How much every reply holds, until the user asks for the other mode in a session.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Mode {
    /// The smallest reply that answers the request.
    Concise,
    /// An overview, then the complete detail.
    Verbose,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Concise => "concise",
            Self::Verbose => "verbose",
        }
    }

    fn other(self) -> Self {
        match self {
            Self::Concise => Self::Verbose,
            Self::Verbose => Self::Concise,
        }
    }

    /// The first installation shows both modes. Enter keeps the concise default.
    fn ask() -> Result<Self> {
        let mut out = io::stdout().lock();
        writeln!(out, "Reply mode for every new session:")?;
        writeln!(
            out,
            "  1. concise  the smallest reply that answers (default)"
        )?;
        writeln!(out, "  2. verbose  an overview, then the complete detail")?;
        for _ in 0..3 {
            write!(out, "Choose 1 or 2 [1]: ")?;
            out.flush()?;
            let mut answer = String::new();
            // A closed or unreadable input keeps the default: the prompt never blocks setup.
            if io::stdin().lock().read_line(&mut answer).unwrap_or(0) == 0 {
                writeln!(out)?;
                break;
            }
            match answer.trim().to_ascii_lowercase().as_str() {
                "" | "1" | "concise" => return Ok(Self::Concise),
                "2" | "verbose" => return Ok(Self::Verbose),
                _ => writeln!(out, "Enter 1 for concise or 2 for verbose.")?,
            }
        }
        writeln!(out, "No choice made. Using concise.")?;
        Ok(Self::Concise)
    }

    /// Rules that name no default mode are concise, and stay as they are.
    fn apply(self, skill: String) -> Result<String> {
        if self == Self::Concise {
            return Ok(skill);
        }
        ensure!(
            skill.matches(CONCISE).count() == 1,
            "These rules have no verbose mode. Update Marshal, then run marshal setup --mode verbose."
        );
        Ok(skill.replace(CONCISE, VERBOSE))
    }
}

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
    // A verbose default needs the verbose rules in every reply. Rules without the heading
    // predate the split and load whole.
    Ok(match body.find(ON_DEMAND) {
        Some(end) if !body.contains(VERBOSE) => &body[..=end],
        _ => body,
    })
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
            // A timeout, a reset or a busy server can pass on the next attempt.
            "--retry",
            "2",
            "--retry-delay",
            "2",
            "--retry-max-time",
            "90",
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
    about = "Enable compact reports for your coding agents: AGY, Codex, Claude Code, Pi, OMP and OpenCode"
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
    /// Reply mode for every new session. Setup keeps the current mode without this option.
    #[arg(long, value_enum, conflicts_with_all = ["refresh", "uninstall"])]
    mode: Option<Mode>,
    /// The coding agents to install for, such as codex,claude. On an installation this
    /// becomes the whole set: an agent that you leave out is removed. With --uninstall,
    /// only these agents are removed.
    #[arg(long, value_delimiter = ',', value_parser = hosts::ids(), conflicts_with = "refresh")]
    hosts: Option<Vec<String>>,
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
    let all = hosts::ids();
    // An agent with another Marshal profile is not part of this installation.
    let installed: Vec<String> = all
        .iter()
        .filter(|agent| {
            state
                .agents
                .get(**agent)
                .is_some_and(|mode| mode == "report")
        })
        .map(|agent| (*agent).to_owned())
        .collect();
    let first = installed.is_empty();
    if opts.uninstall && first {
        println!("No managed report profile found.");
        return Ok(0);
    }
    ensure!(
        !(opts.refresh && first),
        "No installation to update. Run marshal setup first."
    );
    let stored = if state.reply_mode.as_deref() == Some("verbose") {
        Mode::Verbose
    } else {
        Mode::Concise
    };
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    let named = opts.hosts.clone().map(|mut hosts| {
        hosts.sort_by_key(|host| all.iter().position(|id| id == host));
        hosts.dedup();
        hosts
    });
    // The agents that hold the rules after this run, and the ones that lose them.
    let (selected, removed): (Vec<String>, Vec<String>) = if opts.uninstall {
        let gone = named.unwrap_or_else(|| installed.clone());
        (
            Vec::new(),
            gone.into_iter()
                .filter(|host| installed.contains(host))
                .collect(),
        )
    } else if let Some(hosts) = named {
        let gone = installed
            .iter()
            .filter(|host| !hosts.contains(host))
            .cloned()
            .collect();
        (hosts, gone)
    } else if !first {
        (installed.clone(), Vec::new())
    } else if interactive && !opts.preview {
        (hosts::pick(&home)?, Vec::new())
    } else {
        (all.map(str::to_owned).to_vec(), Vec::new())
    };
    for agent in selected.iter().chain(&removed).map(String::as_str) {
        let custom = routes::custom_location(agent);
        ensure!(
            custom.is_empty() || opts.uninstall,
            "Custom location for {agent}: {custom}. Unset it, or leave this agent out with --hosts."
        );
        let mode = state.agents.get(agent).map(String::as_str);
        ensure!(
            mode.is_none_or(|mode| mode == "report"),
            "{agent} has the Marshal plugin from manage-install. Remove it with marshal manage-install uninstall --agent {agent} --user --apply, or leave this agent out with --hosts."
        );
    }
    // Ask only when the installation can go ahead.
    let mode = match opts.mode {
        Some(mode) => mode,
        None if first && interactive && !opts.preview => Mode::ask()?,
        None => stored,
    };
    let announce = !opts.uninstall && (first || opts.mode.is_some());
    // The mode belongs to the installation: it goes when the last agent goes.
    let emptied = selected.is_empty() && removed.len() == installed.len();
    state.reply_mode = (mode == Mode::Verbose && !emptied).then(|| mode.name().to_owned());
    let skill = if opts.refresh {
        download()?
    } else {
        SKILL.into()
    };
    instructions(&skill)?;
    // Published rules are concise. Only setup on this machine selects verbose.
    ensure!(
        !skill.contains(VERBOSE) && skill.matches(CONCISE).count() <= 1,
        "Invalid reply mode in the report instructions"
    );
    // A daily refresh must not fail on rules that predate the modes: it keeps them concise.
    let skill = if opts.refresh && !skill.contains(CONCISE) {
        if mode == Mode::Verbose {
            eprintln!(
                "These rules name no reply mode, so replies are concise until the next update."
            );
        }
        skill
    } else {
        mode.apply(skill)?
    };
    let source = tempfile::tempdir()?;
    fs::write(source.path().join("SKILL.md"), skill)?;
    let mut changes = Vec::new();
    let overlay = Overlay::new();
    for (hosts, action) in [(&removed, "uninstall"), (&selected, action)] {
        let plan = Plan {
            root: &home,
            source: source.path(),
            scope: "user",
            action,
            selected: hosts,
            overlay: &overlay,
        };
        for host in hosts {
            let (next, ops) = plan
                .prepare(&state, host, "report")
                .with_context(|| format!("Cannot {action} {host}"))?;
            state = next;
            changes.extend(ops);
        }
    }
    let profile_changes = changes.len();
    // A mode change on an existing installation leaves daily updates as they are:
    // an offline installation must not start to download rules.
    // The same holds for a change of the agents, and for removing only some of them.
    let keeps_schedule =
        (opts.mode.is_some() || opts.hosts.is_some()) && !first && !opts.offline && !emptied;
    if !opts.refresh && !keeps_schedule {
        schedule::plan(&home, !opts.offline && !emptied, &mut changes)?;
    }
    let scheduler_changed = changes.len() > profile_changes;
    let notice = format!(
        "Reply mode: {}. Change it with marshal setup --mode {}, or say \"{} mode\" in a session.",
        mode.name(),
        mode.other().name(),
        mode.other().name()
    );
    if changes.is_empty() {
        println!("Marshal reports are current.");
        if announce {
            println!("{notice}");
        }
        return Ok(0);
    }
    for change in &changes {
        println!("{} {}", change.verb(), change.path);
    }
    if !opts.preview {
        state.with_manifest(&home, &mut changes)?;

        let enable = !opts.offline && !emptied;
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
    if announce {
        println!("{notice}");
    }
    if !opts.preview && !selected.is_empty() {
        println!("Start a new agent session to load the rules.");
    }
    Ok(0)
}
