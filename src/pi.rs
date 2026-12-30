//! Exercise Pi and OMP over their JSON-lines RPC transport.
use crate::codex::{ProcessGroup, isolated_command, manifest, run_bounded};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Seek, Write},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use wait_timeout::ChildExt;

fn status_texts(events: &[Value]) -> Result<Vec<Option<&str>>> {
    let mut texts = Vec::new();
    for event in events {
        ensure!(event.is_object(), "AttributeError: expected an event");
        if event["type"] == "extension_ui_request"
            && event["method"] == "setStatus"
            && event["statusKey"] == "marshal"
        {
            texts.push(event["statusText"].as_str());
        }
    }
    Ok(texts)
}

fn response_entries(response: &Value) -> Result<&[Value]> {
    ensure!(response.is_object(), "TypeError: expected response object");
    let data = response.get("data").context("KeyError: 'data'")?;
    ensure!(data.is_object(), "TypeError: expected response data");
    let items = data
        .get("entries")
        .context("KeyError: 'entries'")?
        .as_array()
        .context("TypeError: expected entries")?;
    ensure!(
        items.iter().all(Value::is_object),
        "AttributeError: expected entry objects"
    );
    Ok(items)
}

fn message_count(response: &Value, custom_type: &str) -> Result<usize> {
    Ok(response_entries(response)?
        .iter()
        .filter(|e| e["type"] == "custom_message" && e["customType"] == custom_type)
        .count())
}

fn latest_enabled(response: &Value) -> Result<bool> {
    let mut state = None;
    for item in response_entries(response)? {
        if item["type"] == "custom" && item["customType"] == "marshal-state" {
            if let Some(data) = item.get("data") {
                ensure!(data.is_object(), "AttributeError: expected state data");
            }
            state = item["data"]["enabled"].as_bool();
        }
    }
    state.context("AssertionError: No persisted marshal state found")
}

const RELOAD_PROBE: &str = r#"import { existsSync } from "node:fs";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
const passthroughProbeFlag = __PASSTHROUGH_PROBE_FLAG__;
export default function (pi: ExtensionAPI) {
  pi.registerCommand("reload-probe", {
    description: "Reload Pi for smoke testing",
    handler: async (_args, ctx) => { await ctx.reload(); },
  });
  pi.on("input", async (event) => {
    if (!existsSync(passthroughProbeFlag) || event.text.trim().toLowerCase() !== "normal mode") {
      return { action: "continue" };
    }
    pi.appendEntry("passthrough-probe", { seen: true });
    return { action: "handled" };
  });
}
"#;
const REGRESSIONS: &[(&str, bool)] = &[
    ("stop adhd mode", false),
    ("Stop ADHD mode.", false),
    ("stop adhd mode, and list the files in src", false),
    ("\"normal mode!\"", false),
    ("'stop adhd mode'.", false),
    ("`stop adhd mode`!", false),
    ("stop adhd mode and list the files in src", false),
    ("stop adhd mode then list the files in src", false),
    ("stop adhd mode\nlist the files in src", false),
    ("how do I get vim back to normal mode?", true),
    ("normal mode?", true),
    ("where is \"stop adhd mode\" handled?", true),
    ("Thanks. Stop ADHD mode.", true),
];

const REGRESSION_PROBE: &str = r#"import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
export default function (pi: ExtensionAPI) {
  pi.on("input", async (event) => {
    pi.appendEntry("passthrough-probe", { seen: true, text: event.text });
    return { action: "handled" };
  });
}
"#;
const HELP: &str = include_str!("../help/check-pi-extension.txt");
const INSTALL_LIMIT: Duration = Duration::from_secs(60);
const REPLY_LIMIT: Duration = Duration::from_secs(30);
/// Bounds the whole check, however many replies arrive within their own limit.
const PROBE_LIMIT: Duration = Duration::from_secs(180);

enum Runtime {
    Pi,
    Omp,
}

impl Runtime {
    fn name(&self) -> &'static str {
        match self {
            Self::Pi => "pi",
            Self::Omp => "omp",
        }
    }
    fn command(&self, agent_dir: &Path) -> Command {
        // OMP reads the same variable as Pi, and finds its other files below the home directory.
        let mut command = isolated_command(self.name(), &agent_dir.join("home"));
        let root = crate::root();
        command
            .env("PWD", &root)
            .current_dir(root)
            .env("PI_CODING_AGENT_DIR", agent_dir)
            .env("PI_SKIP_VERSION_CHECK", "1")
            .env("PI_TELEMETRY", "0");
        command
    }
    fn client(&self, agent_dir: &Path) -> Command {
        let mut command = self.command(agent_dir);
        command.args(["--mode", "rpc", "--no-session"]);
        if matches!(self, Self::Omp) {
            let root = crate::root();
            command
                .args(["--no-extensions", "-e"])
                .arg(&root)
                .arg("--skill")
                .arg(root.join("skills/marshal"));
        }
        command
    }
}

fn parse_args(args: &[String]) -> Result<Option<Runtime>> {
    let mut iter = args.iter();
    let mut runtime = Runtime::Pi;
    let mut unknown = Vec::new();
    while let Some(arg) = iter.next() {
        if matches!(arg.as_str(), "-h" | "--help") {
            print!("{HELP}");
            return Ok(None);
        }
        let name = if let Some(value) = arg.strip_prefix("--runtime=") {
            value
        } else if arg.starts_with("--") && arg.len() > 2 && "--runtime".starts_with(arg) {
            iter.next()
                .filter(|s| !s.starts_with('-'))
                .context("argument --runtime: expected one argument")?
        } else {
            unknown.push(arg.as_str());
            continue;
        };
        runtime = match name {
            "pi" => Runtime::Pi,
            "omp" => Runtime::Omp,
            _ => bail!(
                "argument --runtime: invalid choice: {} (choose from 'pi', 'omp')",
                crate::help::quoted(name),
            ),
        };
    }
    ensure!(
        unknown.is_empty(),
        "unrecognized arguments: {}",
        unknown.join(" ")
    );
    Ok(Some(runtime))
}

fn validate_package_manifest() -> Result<()> {
    let root = crate::root();
    let package = manifest(&root, "package.json")?;
    let kimi = manifest(&root, "kimi.plugin.json")?;
    for field in ["name", "version", "description", "license", "homepage"] {
        ensure!(
            package.get(field) == kimi.get(field),
            "AssertionError: package.json and kimi.plugin.json disagree on {field}"
        );
    }
    ensure!(
        package["pi"] == json!({"extensions":["./extensions/marshal.ts"],"skills":["./skills"]}),
        "AssertionError: package.json does not declare the Pi extension and skills"
    );
    ensure!(
        package["omp"] == json!({"extensions":["./extensions/marshal.ts"]}),
        "AssertionError: package.json does not declare the OMP extension"
    );
    Ok(())
}

/// How long a host gets to exit after its input ends, and again after SIGTERM.
const SHUTDOWN: Duration = Duration::from_secs(5);

/// Ask a process to stop. `Child::kill` sends SIGKILL, which a host cannot handle.
fn terminate(pid: u32) -> bool {
    cfg!(unix)
        && Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
}

struct RpcClient {
    process: ProcessGroup,
    deadline: Instant,
    stderr: fs::File,
    lines: mpsc::Receiver<std::io::Result<String>>,
}

struct Reply {
    data: Value,
    events: Vec<Value>,
}

impl Reply {
    fn check(&self) -> Result<()> {
        ensure!(
            self.data["success"] == true,
            "AssertionError: the host reported a failed request: {}",
            self.data
        );
        Ok(())
    }
    fn has_active_status(&self) -> Result<bool> {
        Ok(status_texts(&self.events)?
            .iter()
            .flatten()
            .any(|s| s.contains("ADHD ON")))
    }
    fn cleared_status(&self) -> Result<bool> {
        Ok(status_texts(&self.events)?.contains(&None))
    }
    fn no_agent_start(&self) -> Result<()> {
        ensure!(
            !self.events.iter().any(|v| v["type"] == "agent_start"),
            "AssertionError: a command started an agent turn"
        );
        Ok(())
    }
}

impl RpcClient {
    fn open(cmd: &mut Command, deadline: Instant) -> Result<Self> {
        let stderr = tempfile::tempfile()?;
        let mut process = ProcessGroup::spawn(
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(stderr.try_clone()?),
        )?;
        let stdout = process
            .child()
            .stdout
            .take()
            .context("RuntimeError: Agent RPC stdout is unavailable")?;
        let (sender, lines) = mpsc::sync_channel(256);
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            process,
            deadline,
            stderr,
            lines,
        })
    }

    fn diagnostics(&mut self) -> Result<String> {
        self.stderr.rewind()?;
        let mut contents = String::new();
        self.stderr.read_to_string(&mut contents)?;
        Ok(contents)
    }

    fn receive(&mut self, expected: Option<&str>) -> Result<Reply> {
        let mut events = Vec::new();
        loop {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            ensure!(
                !remaining.is_zero(),
                "TimeoutError: Agent RPC probe exceeded its overall time limit"
            );
            let event: Value = match self.lines.recv_timeout(remaining.min(REPLY_LIMIT)) {
                Ok(line) => serde_json::from_str(&line?)?,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let action = if expected.is_some() {
                        "responding"
                    } else {
                        "emitting the expected event"
                    };
                    bail!(
                        "RuntimeError: Agent RPC exited before {action}: {}",
                        self.diagnostics()?
                    )
                }
                Err(mpsc::RecvTimeoutError::Timeout) if remaining < REPLY_LIMIT => continue,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let action = if expected.is_some() {
                        "respond"
                    } else {
                        "emit the expected event"
                    };
                    bail!(
                        "TimeoutError: Agent RPC did not {action} within {} seconds",
                        REPLY_LIMIT.as_secs()
                    )
                }
            };
            let done = match expected {
                Some(id) => event["type"] == "response" && event["id"] == id,
                None => event["type"] == "available_commands_update",
            };
            if done {
                return Ok(Reply {
                    data: event,
                    events,
                });
            }
            events.push(event);
        }
    }

    fn request(&mut self, id: &str, mut command: Value) -> Result<Reply> {
        command["id"] = json!(id);
        let stdin = self
            .process
            .child()
            .stdin
            .as_mut()
            .context("RuntimeError: Agent RPC stdin is unavailable")?;
        // A host that has already exited closes this pipe. Report it as a failed host: a bare
        // broken-pipe error would look like a reader that closed this command's own output,
        // which ends the command as a success.
        let sent = writeln!(stdin, "{command}").and_then(|()| stdin.flush());
        if sent.is_err() {
            bail!(
                "RuntimeError: Agent RPC exited before responding: {}",
                self.diagnostics()?
            );
        }
        self.receive(Some(id))
    }

    fn prompt(&mut self, id: &str, message: &str) -> Result<Reply> {
        self.request(id, json!({"type":"prompt","message":message}))
    }

    fn entries(&mut self, id: &str) -> Result<Value> {
        Ok(self.request(id, json!({"type":"get_entries"}))?.data)
    }

    fn close(mut self) -> Result<()> {
        let child = self.process.child();
        child.stdin.take();
        let mut asked = false;
        let status = match child.wait_timeout(SHUTDOWN)? {
            Some(status) => status,
            None => {
                asked = terminate(child.id());
                child.wait_timeout(SHUTDOWN)?.with_context(|| {
                    format!(
                        "RuntimeError: Agent RPC did not exit within {} seconds of the end of its input",
                        2 * SHUTDOWN.as_secs()
                    )
                })?
            }
        };
        // A host stops on request either by dying of SIGTERM or through a handler that exits
        // with the shell's code for it, 128 + 15.
        #[cfg(unix)]
        let stopped = asked
            && (std::os::unix::process::ExitStatusExt::signal(&status) == Some(15)
                || status.code() == Some(143));
        #[cfg(not(unix))]
        let stopped = asked;
        ensure!(
            status.success() || stopped,
            "RuntimeError: Agent RPC exited with {}: {}",
            status.code().unwrap_or(-1),
            self.diagnostics()?
        );
        Ok(())
    }
}

fn test_commands(reply: &Reply, names: &Value) -> Result<()> {
    for name in ["marshal", "skill:marshal"] {
        ensure!(
            names
                .as_array()
                .is_some_and(|cmds| cmds.iter().any(|cmd| cmd["name"] == name)),
            "AssertionError: the command {name} is not registered"
        );
    }
    ensure!(
        reply.has_active_status()?,
        "AssertionError: the ADHD ON status is missing at startup"
    );
    Ok(())
}

fn test_omp(client: &mut RpcClient) -> Result<()> {
    let startup = client.receive(None)?;
    test_commands(&startup, &startup.data["commands"])?;
    client
        .request("new-session", json!({"type":"new_session"}))?
        .check()?;
    let messages = client.request("messages-new-session", json!({"type":"get_messages"}))?;
    let messages = messages.data["data"]["messages"]
        .as_array()
        .context("KeyError: 'messages'")?;
    ensure!(
        messages
            .iter()
            .filter(|m| m["customType"] == "marshal-rules")
            .count()
            == 1,
        "AssertionError: Rules were not injected into the session opened by /new"
    );
    Ok(())
}

fn test_pi(client: &mut RpcClient, flag: &Path) -> Result<()> {
    let commands = client.request("commands", json!({"type":"get_commands"}))?;
    test_commands(&commands, &commands.data["data"]["commands"])?;
    let entries = client.entries("entries-startup")?;
    ensure!(
        message_count(&entries, "marshal-rules")? == 1
            && message_count(&entries, "marshal-disabled")? == 0,
        "AssertionError: startup should inject the rules once and no disabled marker"
    );
    let reload = client.prompt("reload-enabled", "/reload-probe")?;
    reload.check()?;
    ensure!(
        reload.has_active_status()?,
        "AssertionError: the ADHD ON status is missing after a reload"
    );
    ensure!(
        message_count(&client.entries("entries-reloaded")?, "marshal-rules")? == 1,
        "AssertionError: Rules were injected twice for one active session"
    );

    let off = client.prompt("toggle-off", "/marshal")?;
    off.check()?;
    ensure!(
        off.cleared_status()?,
        "AssertionError: /marshal did not clear the status"
    );
    let entries = client.entries("entries-toggled-off")?;
    ensure!(
        !latest_enabled(&entries)? && message_count(&entries, "marshal-disabled")? == 1,
        "AssertionError: /marshal should turn the mode off and add one disabled marker"
    );

    let reload = client.prompt("reload-disabled", "/reload-probe")?;
    reload.check()?;
    ensure!(
        !reload.has_active_status()?,
        "AssertionError: a reload turned a disabled mode on"
    );
    let entries = client.entries("entries-reload-disabled")?;
    ensure!(
        message_count(&entries, "marshal-rules")? == 1
            && message_count(&entries, "marshal-disabled")? == 1,
        "AssertionError: a reload while off changed the injected messages"
    );

    let on = client.prompt("toggle-on", "/marshal")?;
    on.check()?;
    ensure!(
        on.has_active_status()?,
        "AssertionError: /marshal did not restore the ADHD ON status"
    );
    let entries = client.entries("entries-toggled-on")?;
    ensure!(
        latest_enabled(&entries)? && message_count(&entries, "marshal-rules")? == 2,
        "AssertionError: /marshal should turn the mode on and inject the rules a second time"
    );

    client.prompt("explicit-off", "/marshal off")?.check()?;
    let skill = client.prompt("skill-alias", "/skill:marshal")?;
    skill.check()?;
    skill.no_agent_start()?;
    let entries = client.entries("entries-enabled")?;
    ensure!(
        latest_enabled(&entries)? && message_count(&entries, "marshal-rules")? == 3,
        "AssertionError: /skill:marshal should turn the mode on and inject the rules a third time"
    );

    let stop = client.prompt("stop-phrase", "normal mode")?;
    stop.check()?;
    ensure!(
        stop.cleared_status()?,
        "AssertionError: the phrase normal mode did not clear the status"
    );
    ensure!(
        !latest_enabled(&client.entries("entries-stopped")?)?,
        "AssertionError: the phrase normal mode did not turn the mode off"
    );

    for (id, text, handled) in [
        ("stop-punctuated", "Stop ADHD mode.", true),
        ("stop-quoted", "\"normal mode\"", true),
        (
            "stop-then-task",
            "stop adhd mode, and list the files in src",
            false,
        ),
        (
            "stop-and-task",
            "Stop ADHD mode and list the files in src",
            false,
        ),
    ] {
        client.prompt(&format!("{id}-on"), "/marshal on")?.check()?;
        let stop = client.prompt(id, text)?;
        let reason = if handled {
            "was not handled"
        } else {
            "was swallowed instead of passed on"
        };
        ensure!(
            stop.data["success"] == handled,
            "AssertionError: {} {reason}",
            crate::help::quoted(text)
        );
        ensure!(
            stop.cleared_status()?,
            "AssertionError: {} left the ADHD ON status",
            crate::help::quoted(text)
        );
        ensure!(
            !latest_enabled(&client.entries(&format!("{id}-entries"))?)?,
            "AssertionError: {} did not turn ADHD mode off",
            crate::help::quoted(text)
        );
    }
    client.prompt("mention-on", "/marshal on")?.check()?;
    for (id, text) in [
        ("mention-question", "How do I get vim back to normal mode?"),
        ("mention-later", "Thanks. Stop ADHD mode."),
        ("mention-unknown-suffix", "normal mode?"),
    ] {
        client.prompt(id, text)?;
        ensure!(
            latest_enabled(&client.entries(&format!("{id}-entries"))?)?,
            "AssertionError: {} turned ADHD mode off",
            crate::help::quoted(text)
        );
    }
    client.prompt("mention-off", "/marshal off")?.check()?;
    fs::File::create(flag)?;
    client
        .prompt("disabled-passthrough", "normal mode")?
        .check()?;
    ensure!(
        response_entries(&client.entries("entries-passthrough")?)?
            .iter()
            .any(|entry| entry["type"] == "custom"
                && entry["customType"] == "passthrough-probe"
                && entry["data"]["seen"] == true),
        "AssertionError: Disabled mode swallowed ordinary input"
    );
    Ok(())
}

fn test_regressions(client: &mut RpcClient) -> Result<()> {
    for (index, &(message, expected)) in REGRESSIONS.iter().enumerate() {
        client
            .prompt(&format!("regression-enable-{index}"), "/marshal on")?
            .check()?;
        let response = client.prompt(&format!("regression-prompt-{index}"), message)?;
        response.check()?;
        response.no_agent_start()?;
        let reply = client.entries(&format!("regression-entries-{index}"))?;
        ensure!(
            latest_enabled(&reply)? == expected,
            "AssertionError: {message}"
        );
        if expected || message.contains("list the files") {
            ensure!(response_entries(&reply)?.iter().any(|e|e["customType"]=="passthrough-probe" && e["data"]["text"]==message),"AssertionError: Input was not passed through unchanged");
        }
    }
    Ok(())
}

/// The result of a probe step and of the host's shutdown. The step's error is the cause, so
/// it comes first; a shutdown error alone still fails the check.
fn finish<T>(result: Result<T>, closed: Result<()>) -> Result<T> {
    match (result, closed) {
        (Err(error), Err(close)) => {
            Err(error.context(format!("The host also failed to shut down: {close:#}")))
        }
        (Err(error), Ok(())) => Err(error),
        (Ok(_), Err(close)) => Err(close),
        (Ok(value), Ok(())) => Ok(value),
    }
}

pub fn run(args: &[String]) -> Result<i32> {
    let runtime = match parse_args(args) {
        Ok(Some(runtime)) => runtime,
        Ok(None) => return Ok(0),
        Err(error) => {
            eprintln!(
                "{}\ncheck_pi_extension.py: error: {error}",
                HELP.lines().next().context("Missing usage")?
            );
            return Ok(2);
        }
    };
    validate_package_manifest()?;
    let root = crate::root();
    let name = runtime.name();
    let scratch = tempfile::Builder::new()
        .prefix(&format!("marshal-{name}-"))
        .tempdir()?;
    let dir = scratch.path();
    fs::create_dir(dir.join("home"))?;
    let deadline = Instant::now() + PROBE_LIMIT;
    if matches!(runtime, Runtime::Pi) {
        let (status, _, stderr) = run_bounded(
            runtime.command(dir).arg("install").arg(&root),
            INSTALL_LIMIT,
        )?;
        ensure!(
            status.success(),
            "subprocess.CalledProcessError: Command '['pi', 'install', '{}']' returned non-zero exit status {status}.\n{}",
            root.display(),
            String::from_utf8_lossy(&stderr)
        );
    }

    let reload = dir.join("reload-probe.ts");
    let flag = dir.join("passthrough-probe-enabled");
    fs::write(
        &reload,
        RELOAD_PROBE.replace("__PASSTHROUGH_PROBE_FLAG__", &serde_json::to_string(&flag)?),
    )?;
    let mut client = RpcClient::open(
        runtime.client(dir).arg("-e").arg(reload).arg("--adhd"),
        deadline,
    )?;
    if matches!(runtime, Runtime::Omp) {
        finish(test_omp(&mut client), client.close())?;
    } else {
        finish(test_pi(&mut client, &flag), client.close())?;

        let regression = dir.join("regression-probe.ts");
        fs::write(&regression, REGRESSION_PROBE)?;
        let mut client = RpcClient::open(
            runtime
                .command(dir)
                .args(["--mode", "rpc", "--no-session", "--no-extensions", "-e"])
                .arg(root.join("extensions/marshal.ts"))
                .arg("-e")
                .arg(regression),
            deadline,
        )?;
        finish(test_regressions(&mut client), client.close())?;

        fs::File::create(dir.join(".marshal-always"))?;
        let mut client = RpcClient::open(&mut runtime.client(dir), deadline)?;
        let result = client.request("always-on", json!({"type":"get_state"}));
        let state = finish(result, client.close())?;
        ensure!(
            state.has_active_status()?,
            "AssertionError: the always-on flag did not activate the mode"
        );
    }
    println!("{name} extension smoke test passed");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_events_include_only_marshal_and_preserve_clear() -> Result<()> {
        let records = json!([
          {"type":"extension_ui_request","method":"setStatus","statusKey":"other","statusText":"ignored"},
          {"type":"extension_ui_request","method":"setStatus","statusKey":"marshal","statusText":"ADHD ON"},
          {"type":"extension_ui_request","method":"setStatus","statusKey":"marshal"}
        ]);
        assert_eq!(
            status_texts(records.as_array().unwrap())?,
            [Some("ADHD ON"), None]
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn steady_events_do_not_extend_the_overall_limit() -> Result<()> {
        let started = Instant::now();
        let mut client = RpcClient::open(
            Command::new("sh").args(["-c", "while echo '{}'; do sleep 0.05; done"]),
            started + Duration::from_millis(500),
        )?;
        let error = client.receive(None).err().context("probe did not stop")?;
        assert!(error.to_string().contains("overall time limit"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(10));
        Ok(())
    }

    #[test]
    fn restored_state_and_message_counts_are_distinct() -> Result<()> {
        let response = json!({"data":{"entries":[
           {"type":"custom","customType":"marshal-state","data":{"enabled":true}},
           {"type":"custom_message","customType":"marshal-rules"},
           {"type":"custom","customType":"marshal-state","data":{"enabled":false}}
        ]}});
        assert!(!latest_enabled(&response)?);
        assert_eq!(message_count(&response, "marshal-rules")?, 1);
        assert!(latest_enabled(&json!({"data":{"entries":[]}})).is_err());
        Ok(())
    }
}
