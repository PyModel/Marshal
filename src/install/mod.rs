mod content;
mod files;
mod routes;
pub(crate) mod setup;

use anyhow::{Result, ensure};
use content::{Overlay, Plan, State};
use routes::{AGENTS, capability, custom_location, guidance, route};
use std::{env, path::PathBuf};

const ACTIONS: &[&str] = &["list", "export", "install", "update", "uninstall", "status"];
const MODES: &[&str] = &["on-demand", "always-on"];

fn matrix() {
    println!("agent | project on-demand / always-on | user on-demand / always-on");
    for agent in AGENTS {
        let [project, user] = ["project", "user"].map(|scope| {
            MODES
                .iter()
                .map(|mode| capability(agent, scope, mode))
                .collect::<Vec<_>>()
                .join(" / ")
        });
        println!("{agent} | {project} | {user}");
    }
    println!(
        "Automatic: install/update/uninstall/status. Guided: manual steps only. Unsupported: export fallback."
    );
}

#[derive(Debug, Default)]
struct Request<'a> {
    action: &'a str,
    agents: Vec<String>,
    root: PathBuf,
    scope: &'a str,
    apply: bool,
    mode: Option<&'a str>,
}

impl Request<'_> {
    fn execute(&self) -> Result<i32> {
        let root = self.root.canonicalize()?;
        let source = crate::root();
        let _lock = files::Lock::acquire(&root, self.apply)?;
        let mut state = State::load(&root, self.scope)?;
        let mut overlay = Overlay::new();
        println!(
            "{}; scope: {}",
            if self.apply { "Apply" } else { "Read-only" },
            root.display()
        );
        let mut code = 0;
        for agent in &self.agents {
            match self.process(agent, &root, &source, &mut state, &mut overlay) {
                Ok(2) if code == 0 => code = 2,
                Ok(1) => code = 1,
                Err(err) => {
                    eprintln!("{agent}: {err}");
                    code = 1;
                }
                _ => {}
            }
        }
        Ok(code)
    }

    fn process(
        &self,
        agent: &str,
        root: &std::path::Path,
        source: &std::path::Path,
        state: &mut State,
        overlay: &mut Overlay,
    ) -> Result<i32> {
        let scope = self.scope;
        let action = self.action;
        if scope == "user" {
            let location = custom_location(agent);
            if !location.is_empty() {
                println!(
                    "{agent}: custom configuration ({location}); default paths not inspected or changed. Use INSTALL.md and export."
                );
                return Ok(2);
            }
        }
        if action == "status" {
            let status = state.status(root, scope, source, agent)?;
            println!("{agent}: {status}");
            // A script that checks the installation needs a failure status for drift.
            return Ok(i32::from(status.contains(", drift: ")));
        }
        if state.agents.get(agent).is_some_and(|mode| mode == "report") {
            println!(
                "{agent}: managed by marshal setup. Use marshal setup --refresh or --uninstall."
            );
            return Ok(2);
        }
        let mode = self
            .mode
            .or_else(|| state.agents.get(agent).map(String::as_str))
            .unwrap_or("on-demand");
        if route(agent, scope, mode).is_none() {
            println!("{agent}: {}", guidance(agent, scope, mode, action, source));
            return Ok(2);
        }
        let plan = Plan {
            root,
            source,
            scope,
            action,
            selected: &self.agents,
            overlay,
        };
        let (next, mut changes) = plan.prepare(state, agent, mode)?;
        println!("{agent}: {action} {mode}; {} file change(s)", changes.len());
        for change in &changes {
            println!(
                "  {}: {}",
                change.verb(),
                files::safe_path(root, &change.path)?.display()
            );
        }
        println!("  manifest: {}", root.join(files::MANIFEST).display());
        if self.apply {
            next.with_manifest(root, &mut changes)?;
            files::commit(root, &changes)?;
            println!("  Applied. Start a new agent session; runtime behavior not verified.");
        } else {
            overlay.extend(changes.into_iter().map(|c| (c.path, c.after)));
        }
        *state = next;
        Ok(0)
    }
}

fn agents() -> Vec<&'static str> {
    let mut names = AGENTS.to_vec();
    names.sort_unstable();
    names
}

fn usage(action: &str, help: bool) -> String {
    let mut output = if action.is_empty() {
        format!(
            "usage: marshal manage-install [-h]\n                         {{{}}} ...",
            ACTIONS.join(",")
        )
    } else {
        format!("usage: marshal manage-install {action} [-h]")
    };
    if action.is_empty() {
        if help {
            output.push_str("\n\nPreview-first, offline management of the canonical skill.\n\npositional arguments:\n  {list,export,install,update,uninstall,status}\n    list                Show capability matrix\n    export              Print canonical Markdown body to stdout\n\noptions:\n  -h, --help            show this help message and exit");
        }
        return output;
    }
    if matches!(action, "list" | "export") {
        if help {
            output.push_str("\n\noptions:\n  -h, --help  show this help message and exit");
        }
        return output;
    }
    let pad = " ".repeat(output.len() - 4);
    let options = format!("--agent {{{}}}", agents().join(","));
    output.push_str(&format!(
        "\n{pad}{options}\n{pad}(--project PROJECT | --user)"
    ));
    if action != "status" {
        output.push_str(" [--apply]");
    }
    if action == "install" {
        output.push_str(&format!("\n{pad}[--mode {{on-demand,always-on}}]"));
    }
    if help {
        output.push_str(&format!("\n\noptions:\n  -h, --help            show this help message and exit\n  {options}\n  --project PROJECT\n  --user"));
        if action != "status" {
            output.push_str("\n  --apply               Opt in to writes in the selected scope");
        }
        if action == "install" {
            output.push_str("\n  --mode {on-demand,always-on}");
        }
    }
    output
}

fn parse<'a>(action: &'a str, args: &'a [String]) -> Result<Request<'a>> {
    let mut request = Request {
        action,
        ..Request::default()
    };
    let mut unknown = Vec::new();
    let mut iter = args.iter().peekable();
    while let Some(token) = iter.next() {
        let (flag, inline) = token
            .split_once('=')
            .map_or((token.as_str(), None), |(k, v)| (k, Some(v)));
        if let Some(value) = inline
            && (flag == "--user" || (flag == "--apply" && action != "status"))
        {
            anyhow::bail!("argument {flag}: ignored explicit argument '{value}'");
        }
        let mut value = || -> Result<&str> {
            inline
                .or_else(|| {
                    iter.next_if(|s| !s.starts_with('-') || s.as_str() == "-")
                        .map(String::as_str)
                })
                .ok_or_else(|| anyhow::anyhow!("argument {flag}: expected one argument"))
        };
        let choice = |name: &str, choices: &[&str]| -> Result<()> {
            ensure!(
                choices.contains(&name),
                "argument {flag}: invalid choice: {} (choose from '{}')",
                crate::help::quoted(name),
                choices.join("', '")
            );
            Ok(())
        };
        match flag {
            "--agent" => {
                let agent = value()?;
                let mut choices = agents();
                if action == "status" {
                    // Only marshal setup installs the AGY plugin, but status must cover it.
                    choices.push("agy");
                }
                choice(agent, &choices)?;
                if !request.agents.iter().any(|a| a == agent) {
                    request.agents.push(agent.to_owned());
                }
            }
            "--mode" if action == "install" => {
                let mode = value()?;
                choice(mode, MODES)?;
                request.mode = Some(mode);
            }
            "--project" => {
                let path = value()?;
                ensure!(
                    request.scope != "user",
                    "argument --project: not allowed with argument --user"
                );
                request.scope = "project";
                request.root = PathBuf::from(if path.is_empty() { "." } else { path });
            }
            "--user" => {
                ensure!(
                    request.scope != "project",
                    "argument --user: not allowed with argument --project"
                );
                request.scope = "user";
                request.root = env::home_dir()
                    .ok_or_else(|| anyhow::anyhow!("Cannot determine home directory"))?;
            }
            "--apply" if action != "status" => request.apply = true,
            _ => unknown.push(token.as_str()),
        }
    }
    ensure!(
        !request.agents.is_empty(),
        "the following arguments are required: --agent"
    );
    ensure!(
        !request.scope.is_empty(),
        "one of the arguments --project --user is required"
    );
    ensure!(
        unknown.is_empty(),
        "unrecognized arguments: {}",
        unknown.join(" ")
    );
    Ok(request)
}

fn invalid(action: &str, message: &str) -> i32 {
    let suffix = if action.is_empty() {
        String::new()
    } else {
        format!(" {action}")
    };
    eprintln!(
        "{}\nmarshal manage-install{suffix}: error: {message}",
        usage(action, false)
    );
    2
}

pub fn run(args: &[String]) -> Result<i32> {
    let Some((first, tail)) = args.split_first() else {
        return Ok(invalid("", "the following arguments are required: action"));
    };
    if matches!(first.as_str(), "-h" | "--help") {
        println!("{}", usage("", true));
        return Ok(0);
    }
    let action = first.as_str();
    if !ACTIONS.contains(&action) {
        return Ok(invalid(
            "",
            &format!(
                "argument action: invalid choice: {} (choose from '{}')",
                crate::help::quoted(action),
                ACTIONS.join("', '")
            ),
        ));
    }
    if tail
        .iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
    {
        println!("{}", usage(action, true));
        return Ok(0);
    }
    if matches!(action, "list" | "export") {
        if !tail.is_empty() {
            return Ok(invalid(
                "",
                &format!("unrecognized arguments: {}", tail.join(" ")),
            ));
        }
        if action == "list" {
            matrix();
        } else {
            print!("{}", content::body(&crate::root())?);
        }
        return Ok(0);
    }
    let request = match parse(action, tail) {
        Ok(r) => r,
        Err(error) => {
            let message = error.to_string();
            let command = if message.starts_with("unrecognized arguments:") {
                ""
            } else {
                action
            };
            return Ok(invalid(command, &message));
        }
    };
    if !request.root.is_dir() {
        return Ok(invalid("", "Selected scope must be an existing directory"));
    }
    match request.execute() {
        Ok(code) => Ok(code),
        Err(error) => {
            eprintln!("{error}");
            Ok(1)
        }
    }
}
