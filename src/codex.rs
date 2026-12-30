//! Verify the installed SessionStart hook against a loopback Responses provider.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use wait_timeout::ChildExt;

fn safe_version(version: &str) -> Result<&str> {
    ensure!(
        matches!(
            Path::new(version)
                .components()
                .collect::<Vec<_>>()
                .as_slice(),
            [Component::Normal(_)]
        ),
        "Invalid plugin version"
    );
    Ok(version)
}

pub(super) fn manifest(root: &Path, file: &str) -> Result<Value> {
    let path = root.join(file);
    Ok(serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("reading {}", path.display()))?,
    )?)
}

fn validate_codex_manifest(root: &Path) -> Result<String> {
    let codex = manifest(root, ".codex-plugin/plugin.json")?;
    let claude = manifest(root, ".claude-plugin/plugin.json")?;
    let plugin = manifest(root, "plugin.json")?;
    let marketplace = manifest(root, ".agents/plugins/marketplace.json")?;
    for field in ["name", "version"] {
        for (name, item) in [
            (".codex-plugin/plugin.json", &codex),
            ("plugin.json", &plugin),
        ] {
            ensure!(
                item.get(field) == claude.get(field),
                "AssertionError: {name} and .claude-plugin/plugin.json disagree on {field}"
            );
        }
    }
    ensure!(
        codex["skills"] == "./skills/",
        "AssertionError: Expected skills './skills/' in .codex-plugin/plugin.json, got {}",
        repr(&codex["skills"])
    );
    let hooks = &plugin["extensions"]["com.openai"]["hooks"];
    ensure!(
        hooks == "./hooks/hooks.json",
        "AssertionError: Expected extensions.com.openai.hooks='./hooks/hooks.json' in plugin.json, got {}",
        repr(hooks)
    );
    ensure!(
        marketplace["plugins"]
            .as_array()
            .is_some_and(|items| items.iter().any(|p| p["name"] == codex["name"])),
        "AssertionError: {} missing from .agents/plugins/marketplace.json",
        repr(&codex["name"])
    );
    Ok(safe_version(codex["version"].as_str().context("KeyError: 'version'")?)?.to_owned())
}

fn repr(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::String(text) => format!("'{text}'"),
        _ => value.to_string(),
    }
}

fn extract_developer_texts(payload: &Value) -> Result<Vec<&str>> {
    let mut texts = Vec::new();
    let Some(input) = payload
        .as_object()
        .context("AttributeError: expected request object")?
        .get("input")
    else {
        return Ok(texts);
    };
    for item in input
        .as_array()
        .context("TypeError: expected request items")?
    {
        if item["role"] != "developer" {
            continue;
        }
        if let Some(blocks) = item.get("content") {
            texts.extend(
                blocks
                    .as_array()
                    .context("TypeError: expected content blocks")?
                    .iter()
                    .filter_map(|block| block["text"].as_str()),
            );
        }
    }
    Ok(texts)
}

/// Build a command that sees a temporary home and none of the caller's credentials or proxies.
pub(super) fn isolated_command(name: &str, home: &Path) -> Command {
    const ALLOWED: [&str; 9] = [
        "PATH",
        "TMPDIR",
        "TEMP",
        "TMP",
        "LANG",
        "TERM",
        "SystemRoot",
        "ComSpec",
        "PATHEXT",
    ];
    let mut cmd = Command::new(name);
    cmd.env_clear()
        .envs(std::env::vars_os().filter(|(key, _)| {
            let key = key.to_string_lossy();
            key.starts_with("LC_")
                || ALLOWED.iter().any(|allowed| {
                    *allowed == key || (cfg!(windows) && allowed.eq_ignore_ascii_case(&key))
                })
        }))
        .env("HOME", home)
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost");
    if cfg!(windows) {
        cmd.env("USERPROFILE", home);
    }
    cmd
}

/// A child whose descendants also stop when the value is dropped.
pub(super) struct ProcessGroup(pub(super) Child);

impl ProcessGroup {
    pub(super) fn spawn(cmd: &mut Command) -> Result<Self> {
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(cmd, 0);
        cmd.spawn().map(Self).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                anyhow::anyhow!(
                    "RuntimeError: {} executable is not available",
                    cmd.get_program().to_string_lossy()
                )
            } else {
                e.into()
            }
        })
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        // The group outlives its leader, so signal it even after the leader has exited.
        #[cfg(unix)]
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", self.0.id())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Run a command to completion within `limit` and return its status, stdout and stderr.
pub(super) fn run_bounded(
    cmd: &mut Command,
    limit: Duration,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    // Files cannot fill up and block the child as unread pipes can.
    let mut streams = [tempfile::tempfile()?, tempfile::tempfile()?];
    cmd.stdin(Stdio::null())
        .stdout(streams[0].try_clone()?)
        .stderr(streams[1].try_clone()?);
    let mut process = ProcessGroup::spawn(cmd)?;
    let status = process.0.wait_timeout(limit)?.with_context(|| {
        format!(
            "TimeoutExpired: {} timed out after {} seconds",
            cmd.get_program().to_string_lossy(),
            limit.as_secs_f32()
        )
    })?;
    drop(process);
    let mut output = [Vec::new(), Vec::new()];
    for (stream, bytes) in streams.iter_mut().zip(&mut output) {
        stream.rewind()?;
        stream.read_to_end(bytes)?;
    }
    let [stdout, stderr] = output;
    Ok((status, stdout, stderr))
}

const GIT_LIMIT: Duration = Duration::from_secs(30);

fn stage_plugin_checkout(root: &Path, dest: &Path) -> Result<()> {
    let (status, tracked, _) = run_bounded(
        Command::new("git")
            .args(["ls-files", "-z"])
            .current_dir(root),
        GIT_LIMIT,
    )?;
    let mut files = Vec::new();
    if status.success() && !tracked.is_empty() {
        for raw in tracked.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            let path = root.join(std::str::from_utf8(raw)?);
            if path.is_file() {
                files.push(path)
            }
        }
    } else {
        for entry in walkdir::WalkDir::new(root).into_iter().filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some(".git" | "node_modules" | ".pytest_cache" | "__pycache__")
            )
        }) {
            let entry = entry?;
            if entry.file_type().is_file() {
                files.push(entry.into_path())
            }
        }
    }
    for src in files {
        let destination = dest.join(src.strip_prefix(root)?);
        fs::create_dir_all(destination.parent().context("No cache directory")?)?;
        fs::copy(src, destination)?;
    }
    Ok(())
}

const COMPLETION: &str = r#"event: response.completed
data: {"type":"response.completed","response":{"id":"resp_codex_smoke","status":"completed","output":[{"type":"message","id":"msg_codex_smoke","role":"assistant","status":"completed","content":[{"type":"output_text","text":"ok"}]}],"usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}}}

"#;

const SOCKET_LIMIT: Duration = Duration::from_secs(5);

fn accept(server: &TcpListener) -> Result<Option<TcpStream>> {
    let stream = match server.accept() {
        Ok((stream, _)) => stream,
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    // macOS passes the listener's non-blocking mode on to the accepted socket.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(SOCKET_LIMIT))?;
    stream.set_write_timeout(Some(SOCKET_LIMIT))?;
    Ok(Some(stream))
}

/// Answer one request. Only a POST with a body is a model request; anything else gets a 404.
fn respond(mut stream: TcpStream) -> Result<Option<Value>> {
    let mut reader = BufReader::new(&stream);
    let mut length = None;
    let mut post = false;
    for (index, line) in reader.by_ref().take(65536).lines().enumerate() {
        let line = line?;
        if line.is_empty() {
            break;
        }
        if index == 0 {
            post = line.starts_with("POST ");
        } else if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("Content-Length")
        {
            length = Some(value.trim().parse::<u64>()?);
        }
    }
    let Some(size) = length.filter(|_| post) else {
        // A client that probes and disconnects must not end the check.
        let _ = stream.write_all(
            b"HTTP/1.0 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}",
        );
        return Ok(None);
    };
    ensure!(size <= 16 * 1024 * 1024, "Smoke request exceeds 16 MiB");
    let request = serde_json::from_reader(reader.take(size))?;
    write!(
        stream,
        "HTTP/1.0 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{COMPLETION}",
        COMPLETION.len()
    )?;
    Ok(Some(request))
}

fn check_session(server: &TcpListener, version: &str, always_on: bool) -> Result<()> {
    let scratch = tempfile::Builder::new().prefix("codex-smoke-").tempdir()?;
    let root = scratch.path().canonicalize()?;
    let home = root.join("home");
    let codex = home.join(".codex");
    let claude = home.join(".claude");
    let work = root.join("work");
    fs::create_dir_all(&codex)?;
    fs::create_dir(&claude)?;
    fs::create_dir(&work)?;
    if always_on {
        fs::File::create(claude.join(".marshal-always"))?;
    }
    stage_plugin_checkout(
        &crate::root(),
        &codex.join("plugins/cache/marshal/marshal").join(version),
    )?;
    let (status, _, stderr) = run_bounded(
        Command::new("git").args(["init", "-q"]).arg(&work),
        GIT_LIMIT,
    )?;
    ensure!(
        status.success(),
        "git init failed: {}",
        String::from_utf8_lossy(&stderr)
    );
    let port = server.local_addr()?.port();
    let project = serde_json::to_string(&work)?;
    fs::write(
        codex.join("config.toml"),
        format!(
            r#"model = "gpt-5"
model_provider = "local"

[features]
hooks = true

[shell_environment_policy]
inherit = "all"

[projects.{project}]
trust_level = "trusted"

[plugins."marshal@marshal"]
enabled = true

[model_providers.local]
name = "local"
base_url = "http://127.0.0.1:{port}/v1"
env_key = "OPENAI_API_KEY"
wire_api = "responses"
"#
        ),
    )?;
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut process = ProcessGroup::spawn(
        isolated_command("codex", &home)
            .args(["exec", "--dangerously-bypass-hook-trust", "--json", "-C"])
            .arg(&work)
            .arg("hi")
            .current_dir(&work)
            .env("CODEX_HOME", codex)
            .env("CLAUDE_CONFIG_DIR", claude)
            .env("OPENAI_API_KEY", "sk-codex-smoke-dummy")
            .stdout(stdout.try_clone()?)
            .stderr(stderr.try_clone()?)
            .stdin(Stdio::null()),
    )?;
    let mut requests = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(45);
    let status = loop {
        if Instant::now() >= deadline {
            bail!("TimeoutExpired: codex exec timed out after 45 seconds")
        }
        if let Some(stream) = accept(server)? {
            // A client that resets one connection must not end the check: the
            // assertions below still decide the result.
            match respond(stream) {
                Ok(request) => requests.extend(request),
                Err(error) if error.is::<std::io::Error>() => {}
                Err(error) => return Err(error),
            }
        }
        if let Some(status) = process.0.wait_timeout(Duration::from_millis(10))? {
            break status;
        }
    };
    drop(process);
    stdout.rewind()?;
    stderr.rewind()?;
    let out = std::io::read_to_string(stdout)?;
    let err = std::io::read_to_string(stderr)?;
    let flag = if always_on { "True" } else { "False" };
    ensure!(
        status.success(),
        "AssertionError: codex exec (always_on={flag}) failed ({status}):\n{out}\n{err}"
    );
    let combined = format!("{out}\n{err}").to_lowercase();
    for needle in ["hook failed", "invalid session start"] {
        ensure!(
            !combined.contains(needle),
            "AssertionError: Codex reported a hook error ('{needle}'):\nstdout:\n{out}\nstderr:\n{err}"
        );
    }
    ensure!(
        requests.len() == 1,
        "AssertionError: Expected 1 stub request with always_on={flag}, got {}",
        requests.len()
    );
    let blocks = extract_developer_texts(&requests[0])?
        .into_iter()
        .filter(|text| text.contains("ADHD MODE ACTIVE (always-on)"))
        .collect::<Vec<_>>();
    if always_on {
        ensure!(
            blocks.len() == 1,
            "AssertionError: Expected exactly 1 always-on ruleset block in developer messages, found {}",
            blocks.len()
        );
        ensure!(
            blocks[0].contains("### 1. Lead with the next action"),
            "AssertionError: Injected ruleset is missing canonical rule content"
        );
        ensure!(
            !blocks[0].contains("disable-model-invocation:"),
            "AssertionError: YAML frontmatter leaked into injected ruleset"
        );
    } else {
        ensure!(
            blocks.is_empty(),
            "AssertionError: Ruleset was injected without the opt-in flag"
        );
    }
    Ok(())
}

const HELP: &str = "usage: marshal check-codex-plugin [-h]

Smoke-test the Codex plugin and SessionStart hook without a live model call.

options:
  -h, --help  show this help message and exit
";

pub fn run(args: &[String]) -> Result<i32> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
    {
        print!("{HELP}");
        return Ok(0);
    }
    if !args.is_empty() {
        eprintln!(
            "usage: marshal check-codex-plugin [-h]\nmarshal check-codex-plugin: error: unrecognized arguments: {}",
            args.join(" ")
        );
        return Ok(2);
    }
    let version = validate_codex_manifest(&crate::root())?;
    let server = TcpListener::bind(("127.0.0.1", 0))?;
    server.set_nonblocking(true)?;
    check_session(&server, &version, false)?;
    check_session(&server, &version, true)?;
    println!("codex plugin smoke test passed");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_developer_text_counts() -> Result<()> {
        let payload = json!({"input":[
            {"role":"developer","content":[{"text":"One"},{"text":5},{"text":"Two"}]},
            {"role":"assistant","content":[{"text":"ignore"}]}
        ]});
        assert_eq!(extract_developer_texts(&payload)?, ["One", "Two"]);
        Ok(())
    }

    fn exchange(request: &'static str, delay: Duration) -> Result<(Option<Value>, String)> {
        let server = TcpListener::bind(("127.0.0.1", 0))?;
        server.set_nonblocking(true)?;
        let address = server.local_addr()?;
        let client = std::thread::spawn(move || -> std::io::Result<String> {
            let mut stream = TcpStream::connect(address)?;
            std::thread::sleep(delay);
            stream.write_all(request.as_bytes())?;
            std::io::read_to_string(stream)
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = loop {
            if let Some(stream) = accept(&server)? {
                break stream;
            }
            ensure!(Instant::now() < deadline, "client did not connect");
            std::thread::sleep(Duration::from_millis(5));
        };
        let received = respond(stream)?;
        Ok((received, client.join().expect("client thread")?))
    }

    #[test]
    fn slow_client_request_is_read_completely() -> Result<()> {
        let request = "POST /v1/responses HTTP/1.1\r\nContent-Length: 11\r\n\r\n{\"input\":1}";
        let (received, reply) = exchange(request, Duration::from_millis(200))?;
        assert_eq!(received, Some(json!({"input":1})));
        assert!(reply.starts_with("HTTP/1.0 200 OK"), "{reply}");
        Ok(())
    }

    #[test]
    fn requests_without_a_model_body_get_not_found() -> Result<()> {
        for request in [
            "GET /v1/models HTTP/1.1\r\nHost: localhost\r\n\r\n",
            "POST /v1/responses HTTP/1.1\r\n\r\n",
        ] {
            let (received, reply) = exchange(request, Duration::ZERO)?;
            assert_eq!(received, None);
            assert!(reply.starts_with("HTTP/1.0 404"), "{reply}");
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn timed_out_command_stops_its_descendants() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("pid");
        let error = run_bounded(
            Command::new("sh")
                .args(["-c", "sleep 60 & echo $! > \"$1\"; wait", "sh"])
                .arg(&file),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(error.to_string().contains("timed out"), "{error}");
        let pid = fs::read_to_string(file)?.trim().to_owned();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Command::new("kill")
            .args(["-0", &pid])
            .stderr(Stdio::null())
            .status()?
            .success()
        {
            ensure!(Instant::now() < deadline, "descendant is still running");
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    #[test]
    fn manifest_version_is_a_single_component() {
        assert!(safe_version("../plugin").is_err());
        assert!(safe_version("/tmp").is_err());
        assert!(safe_version("1.0.3").is_ok());
    }
}
