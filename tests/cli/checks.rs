#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output},
    time::{Duration, Instant},
};

fn smoke(command: &str, args: &[&str], host: &str, script: &str) -> Output {
    let tmp = tempfile::tempdir().unwrap();
    smoke_in(tmp.path(), command, args, host, script)
}

/// Run a check against a stub host in `dir`, from an environment full of credentials.
fn smoke_in(dir: &Path, command: &str, args: &[&str], host: &str, script: &str) -> Output {
    let exe = dir.join(host);
    fs::write(&exe, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    Command::new(env!("CARGO_BIN_EXE_marshal"))
        .arg(command)
        .args(args)
        .env_clear()
        .env("HOME", dir)
        .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
        .env("LC_ALL", "C")
        .envs(CREDENTIALS.map(|name| (name, "leaked")))
        .output()
        .unwrap()
}

const CREDENTIALS: [&str; 14] = [
    "FAKE_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "OPENAI_ACCESS_TOKEN",
    "OPENAI_BASE_URL",
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_PROFILE",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "DATABASE_PASSWORD",
    "CLIENT_SECRET_ID",
    "HTTPS_PROXY",
    "OMP_PROFILE",
];

/// Shell lines that fail when a credential or the caller's home reaches the host.
const ISOLATED: &str = r#"
if env | grep leaked >&2; then exit 9; fi
test "$HOME" != "${0%/*}"
test -d "$HOME"
test "$LC_ALL" = C
test "$NO_PROXY" = 127.0.0.1,localhost
"#;

fn assert_stopped(pid_file: &Path) {
    let pid = fs::read_to_string(pid_file).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Command::new("kill")
        .args(["-0", pid.trim()])
        .output()
        .unwrap()
        .status
        .success()
    {
        assert!(Instant::now() < deadline, "descendant is still running");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn hosts_receive_no_credentials_and_a_temporary_home() {
    for (command, args, host, expected) in [
        (
            "check-codex-plugin",
            &[][..],
            "codex",
            "Expected 1 stub request",
        ),
        (
            "check-pi-extension",
            &[],
            "pi",
            "Agent RPC exited before responding",
        ),
        (
            "check-pi-extension",
            &["--runtime=omp"],
            "omp",
            "Agent RPC exited before emitting the expected event",
        ),
    ] {
        let out = smoke(command, args, host, ISOLATED);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(expected), "{host}: {stderr}");
    }
}

#[test]
fn codex_help_and_unknown_arguments_do_not_start_the_check() {
    for flag in ["-h", "--help"] {
        let help = smoke("check-codex-plugin", &[flag], "codex", "exit 127");
        assert_eq!(help.status.code(), Some(0), "{help:?}");
        assert!(
            help.stdout
                .starts_with(b"usage: marshal check-codex-plugin")
        );
    }
    let unknown = smoke("check-codex-plugin", &["--bad"], "codex", "exit 127");
    assert_eq!(unknown.status.code(), Some(2));
    assert!(unknown.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&unknown.stderr).contains("unrecognized arguments: --bad"),
        "{unknown:?}"
    );
}

#[test]
fn background_processes_of_a_host_stop_with_the_check() {
    let spawn = "sleep 60 >/dev/null 2>&1 &\necho $! > \"${0%/*}/pid\"\n";
    for (command, host) in [
        ("check-codex-plugin", "codex"),
        ("check-pi-extension", "pi"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let out = smoke_in(tmp.path(), command, &[], host, spawn);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert_stopped(&tmp.path().join("pid"));
    }
}

#[test]
fn pi_help_and_invalid_runtime() {
    let help = smoke("check-pi-extension", &["--help"], "pi", "exit 127");
    assert!(help.status.success());
    assert_eq!(
        String::from_utf8_lossy(&help.stdout),
        "usage: check_pi_extension.py [-h] [--runtime {pi,omp}]\n\nSmoke-test the marshal extension without a model request.\n\noptions:\n  -h, --help          show this help message and exit\n  --runtime {pi,omp}  Agent runtime to exercise (default: pi)\n"
    );
    let invalid = smoke(
        "check-pi-extension",
        &["--runtime", "other"],
        "pi",
        "exit 127",
    );
    assert_eq!(invalid.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&invalid.stderr),
        "usage: check_pi_extension.py [-h] [--runtime {pi,omp}]\ncheck_pi_extension.py: error: argument --runtime: invalid choice: 'other' (choose from 'pi', 'omp')\n"
    );
}

#[test]
fn omp_loads_package_and_opens_a_new_session() {
    let out = smoke(
        "check-pi-extension",
        &["--runtime=omp"],
        "omp",
        r#"
test -d "$PI_CODING_AGENT_DIR"
case "$HOME" in "$PI_CODING_AGENT_DIR"/*) ;; *) exit 9 ;; esac
test "$1 $2 $3 $4" = "--mode rpc --no-session --no-extensions"
echo '{"type":"extension_ui_request","method":"setStatus","statusKey":"marshal","statusText":"ADHD ON"}'
echo '{"type":"available_commands_update","commands":[{"name":"marshal"},{"name":"skill:marshal"}]}'
read -r line
echo '{"id":"new-session","success":true,"type":"response"}'
read -r line
echo '{"id":"messages-new-session","type":"response","data":{"messages":[{"customType":"marshal-rules"}]}}'
"#,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"omp extension smoke test passed\n");
}

#[test]
fn pi_rpc_reports_premature_exit() {
    let out = smoke(
        "check-pi-extension",
        &[],
        "pi",
        r#"
test -d "$PI_CODING_AGENT_DIR"
if [ "$1" = install ]; then exit 0; fi
read -r line
echo "fixture closed" >&2
"#,
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("Agent RPC exited before responding: fixture closed"),
        "{out:?}"
    );
}

#[test]
fn codex_uses_local_stub_and_a_fresh_home_per_mode() {
    let out = smoke(
        "check-codex-plugin",
        &[],
        "codex",
        r#"
test -f "$CODEX_HOME/config.toml"
test -d "$CODEX_HOME/plugins/cache/marshal/marshal"
test "$1" = exec
test "$OPENAI_API_KEY" = sk-codex-smoke-dummy
url=$(sed -n 's/^base_url = "\(http:\/\/127.0.0.1:[0-9]*\/v1\)"$/\1/p' "$CODEX_HOME/config.toml")
test -n "$url"
text=none
if test -f "$CLAUDE_CONFIG_DIR/.marshal-always"; then
    text="ADHD MODE ACTIVE (always-on) ### 1. Lead with the next action"
fi
test "$(curl --silent --output /dev/null --write-out '%{http_code}' "$url/models")" = 404
curl --fail --silent --noproxy '*' --data "{\"input\":[{\"role\":\"developer\",\"content\":[{\"text\":\"$text\"}]}]}" "$url/responses" | grep -q response.completed
"#,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"codex plugin smoke test passed\n");
}

#[test]
fn codex_rejects_failed_hooks_even_on_successful_exit() {
    let out = smoke("check-codex-plugin", &[], "codex", "echo 'Hook failed' >&2");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Codex reported a hook error"),
        "{out:?}"
    );
}

#[test]
fn pi_probes_session_reloads_stop_phrases_and_persisted_opt_in() {
    let out = smoke(
        "check-pi-extension",
        &[],
        "pi",
        r#"
dir="$PI_CODING_AGENT_DIR"
if test "$1" = install; then
    test "$PWD" = "$2"
    touch "$dir/installed"
    exit
fi
test -f "$dir/installed"
test "$1 $2 $3" = "--mode rpc --no-session"
active='{"type":"extension_ui_request","method":"setStatus","statusKey":"marshal","statusText":"ADHD ON"}'
clear='{"type":"extension_ui_request","method":"setStatus","statusKey":"marshal"}'
rules='{"type":"custom_message","customType":"marshal-rules"}'
disabled='{"type":"custom_message","customType":"marshal-disabled"}'
enabled='{"type":"custom","customType":"marshal-state","data":{"enabled":true}}'
off='{"type":"custom","customType":"marshal-state","data":{"enabled":false}}'
while IFS= read -r request; do
    id=$(printf '%s' "$request" | sed -n 's/.*"id": *"\([^"]*\)".*/\1/p')
    success=true
    entries=""
    data='{}'
    case "$id" in
        commands)
            echo "$active"
            data='{"commands":[{"name":"marshal"},{"name":"skill:marshal"}]}'
            ;;
        entries-startup|entries-reloaded) entries="$rules" ;;
        reload-enabled|toggle-on) echo "$active" ;;
        toggle-off|stop-phrase|stop-punctuated|stop-quoted) echo "$clear" ;;
        entries-toggled-off|entries-reload-disabled) entries="$rules,$disabled,$off" ;;
        entries-toggled-on) entries="$rules,$rules,$enabled" ;;
        entries-enabled) entries="$rules,$rules,$rules,$enabled" ;;
        entries-stopped|stop-*-entries) entries="$off" ;;
        stop-then-task|stop-and-task) echo "$clear"; success=false ;;
        mention-*-entries) entries="$enabled" ;;
        entries-passthrough)
            test -e "$dir/passthrough-probe-enabled"
            entries='{"type":"custom","customType":"passthrough-probe","data":{"seen":true}}'
            ;;
        regression-prompt-*)
            message=$(printf '%s' "$request" | sed 's/^.*"message": *"//; s/", *"id":.*//; s/"}$//')
            ;;
        regression-entries-*)
            case "$id" in
                regression-entries-[0-8]) entries="$off" ;;
                *) entries="$enabled" ;;
            esac
            entries="$entries,{\"customType\":\"passthrough-probe\",\"data\":{\"text\":\"$message\"}}"
            ;;
        always-on)
            test -f "$dir/.marshal-always"
            echo "$active"
            ;;
    esac
    if test -n "$entries"; then data="{\"entries\":[$entries]}"; fi
    printf '{"id":"%s","type":"response","success":%s,"data":%s}\n' "$id" "$success" "$data"
done
"#,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"pi extension smoke test passed\n");
}

/// An OMP stub that answers the whole probe, starts a child and then runs `ending` instead
/// of exiting. It records its own PID, the child's PID and each SIGTERM beside itself.
fn omp_that_lingers(dir: &Path, on_term: &str, ending: &str) -> Output {
    smoke_in(
        dir,
        "check-pi-extension",
        &["--runtime=omp"],
        "omp",
        &format!(
            r#"
echo '{{"type":"extension_ui_request","method":"setStatus","statusKey":"marshal","statusText":"ADHD ON"}}'
echo '{{"type":"available_commands_update","commands":[{{"name":"marshal"}},{{"name":"skill:marshal"}}]}}'
read -r line
echo '{{"id":"new-session","success":true,"type":"response"}}'
read -r line
echo '{{"id":"messages-new-session","type":"response","data":{{"messages":[{{"customType":"marshal-rules"}}]}}}}'
here="${{0%/*}}"
echo $$ > "$here/pid"
{on_term}
sleep 60 &
echo $! > "$here/child"
{ending}
"#
        ),
    )
}

#[test]
fn a_host_that_outlives_its_input_is_asked_to_stop() {
    // A handler that exits with 143, and no handler at all, so the host dies of the signal.
    for (on_term, records_signal) in [
        (r#"trap 'echo term > "$here/term"; exit 143' TERM"#, true),
        ("", false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let out = omp_that_lingers(tmp.path(), on_term, "wait");
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"omp extension smoke test passed\n");
        assert_eq!(tmp.path().join("term").exists(), records_signal);
        assert_stopped(&tmp.path().join("pid"));
        assert_stopped(&tmp.path().join("child"));
    }
}

#[test]
fn a_host_that_ignores_the_stop_request_fails_the_check() {
    let tmp = tempfile::tempdir().unwrap();
    let out = omp_that_lingers(
        tmp.path(),
        r#"trap 'echo term > "$here/term"' TERM"#,
        "wait || true\nwait || true",
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("Agent RPC did not exit within 10 seconds of the end of its input"),
        "{out:?}"
    );
    assert!(tmp.path().join("term").exists(), "the host got no SIGTERM");
    assert_stopped(&tmp.path().join("pid"));
    assert_stopped(&tmp.path().join("child"));
}

#[test]
fn a_failed_expectation_names_itself() {
    let out = smoke(
        "check-pi-extension",
        &["--runtime=omp"],
        "omp",
        r#"
echo '{"type":"available_commands_update","commands":[{"name":"marshal"}]}'
read -r line
"#,
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("AssertionError: the command skill:marshal is not registered"),
        "{out:?}"
    );
}
