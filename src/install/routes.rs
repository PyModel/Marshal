use std::{env, path::Path};
pub(super) const AGENTS: &[&str] = &[
    "antigravity",
    "astronclaw",
    "claude",
    "codex",
    "gemini",
    "copilot",
    "hermes",
    "kimi",
    "opencode",
    "pi",
    "omp",
    "qwen",
    "zed",
    "cursor",
    "amp",
    "generic",
];
pub(super) fn route(agent: &str, scope: &str, mode: &str) -> Option<&'static str> {
    if scope == "user" && mode == "report" {
        return super::setup::destination(agent);
    }
    match (agent, scope, mode) {
        ("antigravity", "user", "always-on") => Some(".gemini/GEMINI.md"),
        ("claude", _, "on-demand") => Some(".claude/skills"),
        ("claude", "project", "always-on") => Some("CLAUDE.md"),
        ("claude", "user", "always-on") => Some(".claude/CLAUDE.md"),
        ("codex", _, "on-demand") => Some(".agents/skills"),
        ("codex", "project", "always-on") => Some("AGENTS.md"),
        ("codex", "user", "always-on") => Some(".codex/AGENTS.md"),
        ("gemini", "user", "on-demand") => Some("command"),
        ("gemini", "user", "always-on") => Some(".gemini/GEMINI.md"),
        ("copilot", "project", "on-demand") => Some(".github/skills"),
        ("copilot", "user", "on-demand") => Some(".copilot/skills"),
        ("copilot", "project", "always-on") => Some(".github/copilot-instructions.md"),
        ("hermes", "user", "on-demand") => Some(".hermes/skills"),
        ("hermes", "project", "always-on") => Some("AGENTS.md"),
        ("opencode", _, "on-demand") => Some(".agents/skills"),
        ("opencode", "user", "always-on") => Some(".config/opencode/AGENTS.md"),
        ("zed", "user", "on-demand") => Some(".agents/skills"),
        ("zed", "user", "always-on") => Some(".config/zed/AGENTS.md"),
        ("cursor", _, "on-demand") => Some(".cursor/skills"),
        ("cursor", "project", "always-on") => Some(".cursor/rules/marshal.mdc"),
        _ => None,
    }
}
pub(super) fn custom_location(agent: &str) -> String {
    let keys: &[&str] = match agent {
        "agy" => &["GEMINI_CLI_HOME", "ANTIGRAVITY_CLI_HOME"],
        "pi" => &["PI_CODING_AGENT_DIR"],
        "omp" => &["PI_CODING_AGENT_DIR", "OMP_AGENT_DIR"],
        "claude" => &["CLAUDE_CONFIG_DIR"],
        "codex" => &["CODEX_HOME"],
        "gemini" => &["GEMINI_CLI_HOME"],
        "hermes" => &["HERMES_HOME"],
        "opencode" => &["XDG_CONFIG_HOME", "OPENCODE_CONFIG", "OPENCODE_CONFIG_DIR"],
        "zed" => &["XDG_CONFIG_HOME"],
        "antigravity" => &["GEMINI_CLI_HOME"],
        _ => &[],
    };
    let home = env::var_os("HOME").map(std::path::PathBuf::from);
    let standard = |key: &str| {
        let dir = match key {
            "XDG_CONFIG_HOME" => ".config",
            "CODEX_HOME" => ".codex",
            "CLAUDE_CONFIG_DIR" => ".claude",
            _ => return None,
        };
        home.as_ref().map(|home| home.join(dir))
    };
    keys.iter()
        .copied()
        .filter(|key| {
            env::var_os(key).is_some_and(|value| {
                !value.is_empty() && standard(key).is_none_or(|dir| dir != *value)
            })
        })
        .collect::<Vec<_>>()
        .join(", ")
}
fn native<'a>(agent: &str, uninstall: bool, url: &'a str) -> Option<Vec<&'a str>> {
    let op = if uninstall { "uninstall" } else { "install" };
    let spec = if uninstall {
        "marshal"
    } else {
        "marshal@marshal"
    };
    Some(match agent {
        "antigravity" => vec![
            "agy",
            "plugin",
            op,
            if uninstall {
                "marshal"
            } else {
                env!("CARGO_PKG_REPOSITORY")
            },
        ],
        "claude" => vec!["claude", "plugin", op, spec],
        "codex" => vec![
            "codex",
            "plugin",
            if uninstall { "remove" } else { "add" },
            spec,
        ],
        "pi" => vec!["pi", if uninstall { "remove" } else { "install" }, url],
        "omp" => vec!["omp", "plugin", op, "--scope", "user", "marshal@marshal"],
        "qwen" => vec![
            "qwen",
            "extensions",
            op,
            if uninstall { "marshal" } else { url },
        ],
        _ => return None,
    })
}

fn advice(agent: &str, mode: &str) -> Option<&'static str> {
    match (agent, mode) {
        ("astronclaw", _) => Some(
            "My skills: import SKILL.md, review, then Enable. Update: download/review your copy first; remove with Delete.",
        ),
        ("hermes", _) => Some(
            "Follow the Hermes section; activation is disputed in #118. User always-on requires choosing your persona SOUL.md manually.",
        ),
        ("kimi", _) => Some(
            "Kimi /plugins: Custom -> repository URL -> Trust and install. Update: R; uninstall: D.",
        ),
        ("pi", "always-on") => Some(
            "After native install, use the documented .marshal-always flag in Pi's agent directory; remove it to undo.",
        ),
        ("zed", _) => Some(
            "Zed Skills manager: Create skill from URL, choose Project. Update/reimport or remove there.",
        ),
        ("cursor", "always-on") => Some(
            "Cursor Settings -> Rules -> User Rules: paste exported Markdown; later replace/remove only your pasted text.",
        ),
        ("amp", _) => {
            Some("Use the existing npx skills procedure with -a amp (and -g for user scope).")
        }
        _ => None,
    }
}

pub(super) fn capability(agent: &str, scope: &str, mode: &str) -> &'static str {
    if route(agent, scope, mode).is_some() {
        "automatic"
    } else if (mode == "always-on"
        && matches!(agent, "astronclaw" | "kimi" | "omp" | "qwen" | "amp"))
        || (scope == "project" && matches!(agent, "antigravity" | "pi" | "omp" | "qwen"))
    {
        "unsupported"
    } else {
        "guided"
    }
}

fn available(program: &str) -> bool {
    env::var_os("PATH").is_some_and(|paths| {
        env::split_paths(&paths).any(|path| {
            let executable = path.join(program);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                executable
                    .metadata()
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            }
            #[cfg(not(unix))]
            {
                executable.is_file() || executable.with_extension("exe").is_file()
            }
        })
    })
}

pub(super) fn guidance(
    agent: &str,
    scope: &str,
    mode: &str,
    action: &str,
    source: &Path,
) -> String {
    let support = capability(agent, scope, mode);
    let mut lines = vec![format!(
        "{support}: {mode}, {scope}; no installation changes made."
    )];
    let url = "https://github.com/PyModel/Marshal/tree/main/plugins/marshal";
    if support != "unsupported"
        && let Some(args) = native(agent, action == "uninstall", url)
    {
        if action == "update" {
            lines.push("Use the package-specific Update procedure in INSTALL.md; do not reinstall over edits.".into());
        } else {
            let json = crate::json_line(&serde_json::json!(args));
            lines.push(format!(
                "Native alternative (check prerequisites in INSTALL.md): {json}"
            ));
        }
        if !available(args[0]) {
            lines.push(format!(
                "Dependency missing: {}; install it separately if using the native route.",
                args[0]
            ));
        }
    }
    if let Some(note) = advice(agent, mode) {
        lines.push(note.into());
    }
    // An extracted bundle is removed when this command exits, so its path is not printed.
    if crate::assets::is_checkout() {
        lines.push(format!(
            "Full skill for imports: {}",
            source.join("skills/marshal/SKILL.md").display()
        ));
    }
    lines.push("Portable body: marshal manage-install export".into());
    lines.push("Review the matching INSTALL.md section for mode, scope, activation and undo. Runtime behavior is not verified.".into());
    lines.join("\n  ")
}
