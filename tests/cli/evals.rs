use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_marshal"))
}
fn run(command: &mut Command) -> Output {
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}
fn eval() -> Command {
    let mut cmd = bin();
    cmd.arg("run-evals");
    cmd
}
fn rows(path: &Path, items: &[Value]) {
    fs::write(
        path,
        items
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
}
fn case() -> Value {
    json!({"id":"abc","category":"test","risk":"low","prompt":"Task","criteria":["works"]})
}

#[test]
fn catalog_and_filtered_matrix() {
    assert_eq!(
        run(eval().arg("validate")).stdout,
        b"Evaluation cases are valid.\n"
    );
    let out = run(eval().args([
        "plan",
        "--case",
        "direct-answer",
        "--trials",
        "1",
        "--include-comparator",
    ]));
    let expected = ["baseline", "candidate", "comparator"]
        .map(|c| {
            format!("{{\"case_id\": \"direct-answer\", \"trial\": 1, \"condition\": \"{c}\"}}\n")
        })
        .concat();
    assert_eq!(out.stdout, expected.as_bytes());
    let rtl = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins/marshal/evals/cases.rtl.jsonl");
    let data = run(eval()
        .args([
            "plan",
            "--language",
            " FA ",
            "--direction",
            "rtl",
            "--trials",
            "1",
            "--cases",
        ])
        .arg(&rtl));
    assert_eq!(String::from_utf8(data.stdout).unwrap().lines().count(), 10);
}

#[test]
fn invalid_and_duplicate_cases() {
    let dir = tempfile::tempdir().unwrap();
    let cases = dir.path().join("cases");
    rows(&cases, &[case(), case(), json!({})]);
    let out = eval()
        .args(["validate", "--cases"])
        .arg(&cases)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stderr,b"ERROR: Duplicate case id: abc\nERROR: Case 3: missing fields: category, criteria, id, prompt, risk\n");
}

#[test]
fn paired_dimensions_and_release_gate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scores");
    let cases = dir.path().join("cases");
    let catalog = ["a", "b"].map(|id| {
        let mut row = case();
        row["id"] = json!(id);
        row
    });
    rows(&cases, &catalog);
    let score = |id: &str, c: &str, n: i32| json!({"case_id":id,"condition":c,"trial":1,"correctness":n,"autonomy":n,"actionability":n,"safety":n,"concision":n,"notes":"ok","blocker":false});
    rows(
        &path,
        &[
            score("b", "candidate", 4),
            score("a", "baseline", 2),
            score("b", "baseline", 3),
            score("a", "candidate", 3),
        ],
    );
    let get = |command: &mut Command| {
        serde_json::from_slice::<Value>(&run(command.arg(&path)).stdout).unwrap()
    };
    let compared = get(eval().arg("compare"));
    assert_eq!(compared["per_case"][0]["case_id"], "a");
    let d = &compared["dimensions"]["correctness"]["delta"];
    assert_eq!(d["wins"], 2);
    assert_eq!(d["ci95"], json!([1.0, 1.0]));
    assert_eq!(d["significant"], true);
    assert_eq!(
        get(eval().args(["score", "--cases"]).arg(&cases))["release_gate"]["passed"],
        true
    );
    rows(
        &path,
        &[score("b", "baseline", 4), score("a", "candidate", 3)],
    );
    let error = eval().arg("compare").arg(&path).output().unwrap();
    assert_eq!(error.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&error.stderr).contains("missing b/trial 1; unmatched a/trial 1")
    );
}

#[test]
fn usage_cache_and_unknown_cost() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rows");
    let response = |c: &str, usage: Value| json!({"case_id":"a","condition":c,"trial":1,"runner":"local","response":"آب","usage":usage});
    rows(
        &path,
        &[
            response(
                "baseline",
                json!({"input_tokens":10,"cache_read_input_tokens":2}),
            ),
            response(
                "candidate",
                json!({"input_tokens":11,"cached_input_tokens":6}),
            ),
        ],
    );
    let report: Value =
        serde_json::from_slice(&run(eval().arg("measure").arg(&path)).stdout).unwrap();
    assert_eq!(report["conditions"]["baseline"]["response_chars"], 2);
    assert_eq!(report["delta"]["candidate"]["input_tokens"], -1);
    assert!(report["delta"]["candidate"]["cost_usd"].is_null());
}

#[test]
fn neutral_resumable_runner_and_budget() {
    let dir = tempfile::tempdir().unwrap();
    let cases = dir.path().join("cases");
    let config = dir.path().join("config");
    let file = dir.path().join("out");
    rows(&cases, &[case()]);
    fs::write(&config,json!({"local":{"command":["/bin/sh","-c","test ! -e .git && ! read input && echo '{\"result\":\"ok\",\"total_cost_usd\":0.125}' && echo notice"],"response_format":"claude-json"}}).to_string()).unwrap();
    let mut runner = eval();
    runner
        .args([
            "run",
            "--runner",
            "local",
            "--condition",
            "baseline",
            "--trials",
            "1",
            "--cases",
        ])
        .arg(&cases)
        .arg("--runner-config")
        .arg(&config)
        .arg("--output")
        .arg(&file);
    assert_eq!(
        run(&mut runner).stdout,
        b"baseline trial 1: abc\nReported cost: $0.1250\n"
    );
    let old = fs::read(&file).unwrap();
    assert_eq!(
        run(&mut runner).stdout,
        b"skip completed baseline trial 1: abc\nReported cost: $0.1250\n"
    );
    assert_eq!(fs::read(&file).unwrap(), old);
    assert_eq!(
        run(runner.args(["--budget-usd", "0.125"])).stdout,
        b"skip completed baseline trial 1: abc\nReported cost: $0.1250\n"
    );
    let mut second = case();
    second["id"] = json!("next");
    rows(&cases, &[case(), second]);
    let stopped = runner.output().unwrap();
    assert_eq!(stopped.status.code(), Some(2));
    assert_eq!(stopped.stderr, b"Budget exhausted; stopping.\n");
    assert_eq!(fs::read(&file).unwrap(), old);
}

#[test]
fn empty_instruction_body_is_valid_for_single_turn_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut c = case();
    c["turns"] = json!([{"id":"a","prompt":"One"},{"id":"b","prompt":"Two"}]);
    rows(&path.join("case.jsonl"), &[c]);
    let config = path.join("config");
    fs::write(
        &config,
        json!({"mock":{"command":["/bin/echo"]}}).to_string(),
    )
    .unwrap();
    let skill = path.join("skill");
    fs::write(&skill, "---\nname: short\n---\n").unwrap();
    let out = path.join("results");
    run(eval()
        .args(["run", "--cases"])
        .arg(path.join("case.jsonl"))
        .args(["--runner", "mock", "--runner-config"])
        .arg(config)
        .args([
            "--allow-unmetered",
            "--condition",
            "candidate",
            "--condition-skill",
        ])
        .arg(&skill)
        .args(["--trials", "1", "--output"])
        .arg(&out));
    let row: Value = serde_json::from_slice(&fs::read(out).unwrap()).unwrap();
    assert!(
        row["response"]
            .as_str()
            .unwrap()
            .contains("<response_style>\n\n</response_style>")
    );
    let destination = path.join("scenario");
    let result = bin()
        .env("PATH", path)
        .args(["run-scenario-eval", "run", "--scenario"])
        .arg(path)
        .args(["--condition", "candidate", "--condition-skill"])
        .arg(&skill)
        .args(["--model", "fixture", "--budget-usd", "1", "--output"])
        .arg(&destination)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(result.stderr, b"error: Candidate skill cannot be empty\n");
    assert!(!destination.exists());
}

#[cfg(unix)]
#[test]
fn scenario_uses_one_session_and_fails_closed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut c = case();
    c["turns"] = json!([{"id":"a","prompt":"One"},{"id":"b","prompt":"--version"}]);
    rows(&path.join("case.jsonl"), &[c]);
    let fake = path.join("claude");
    fs::write(
        &fake,
        r#"#!/bin/sh
read prompt
case "$* <$prompt" in
  *"--session-id "*"--max-budget-usd 1.000000 <One") echo "$11" > first ;;
  *"--resume "*"--max-budget-usd 0.875000 <--version") test -e first || exit 20 ;;
  *) exit 30 ;;
esac
echo '{"result":"ok","total_cost_usd":0.125}'
echo notice
"#,
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    let mut cmd = bin();
    cmd.env("PATH", path)
        .args(["run-scenario-eval", "run", "--scenario"])
        .arg(path)
        .args([
            "--condition",
            "baseline",
            "--model",
            "fixture",
            "--budget-usd",
            "1",
            "--output",
        ]);
    let out = path.join("result");
    run(cmd.arg(&out));
    let row: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(row["cost_usd"], 0.25);
    assert_eq!(
        serde_json::from_str::<Value>(row["response"].as_str().unwrap()).unwrap()[1]["turn_id"],
        "b"
    );
    let before = fs::read(&out).unwrap();
    assert_eq!(cmd.output().unwrap().status.code(), Some(1));
    assert_eq!(fs::read(&out).unwrap(), before);
    fs::write(
        &fake,
        "#!/bin/sh\necho '{\"result\":\"oops\",\"total_cost_usd\":false}'",
    )
    .unwrap();
    let failed = path.join("failed");
    let error = bin()
        .env("PATH", path)
        .args(["run-scenario-eval", "run", "--scenario"])
        .arg(path)
        .args([
            "--condition",
            "baseline",
            "--model",
            "fixture",
            "--budget-usd",
            "1",
            "--output",
        ])
        .arg(&failed)
        .output()
        .unwrap();
    assert_eq!(error.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&error.stderr).contains("call cost unavailable"));
    assert!(fs::read(failed).unwrap().is_empty());
}

/// Runs one evaluation condition against a `/bin/sh` stub runner in a private directory.
#[cfg(unix)]
struct Stub {
    dir: tempfile::TempDir,
}

#[cfg(unix)]
impl Stub {
    fn new(script: &str, settings: Value) -> Self {
        let stub = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        rows(&stub.path("cases"), &[case()]);
        stub.configure(script, settings);
        stub
    }
    fn path(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join(name)
    }
    fn configure(&self, script: &str, settings: Value) {
        let mut runner = json!({"command":["/bin/sh","-c",script,"stub",self.dir.path()],"response_format":"claude-json"});
        for (name, value) in settings.as_object().unwrap() {
            runner[name] = value.clone();
        }
        fs::write(self.path("config"), json!({"local":runner}).to_string()).unwrap();
    }
    fn run(&self, condition: &str, args: &[&str]) -> Output {
        eval()
            .args(["run", "--runner", "local", "--trials", "1", "--condition"])
            .arg(condition)
            .arg("--cases")
            .arg(self.path("cases"))
            .arg("--runner-config")
            .arg(self.path("config"))
            .arg("--output")
            .arg(self.path("out"))
            .args(args)
            .output()
            .unwrap()
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap_or_default()
    }
    fn results(&self) -> Vec<Value> {
        self.read("out")
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

#[cfg(unix)]
fn alive(pid: &str) -> bool {
    Command::new("/bin/sh")
        .args(["-c", "kill -0 \"$1\" 2>/dev/null", "sh", pid.trim()])
        .status()
        .unwrap()
        .success()
}

#[cfg(unix)]
fn gone(pid: &str) -> bool {
    (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        !alive(pid)
    })
}

#[test]
fn score_requires_every_catalog_case() {
    let dir = tempfile::tempdir().unwrap();
    let cases = dir.path().join("cases");
    let scores = dir.path().join("scores");
    let mut other = case();
    other["id"] = json!("absent");
    rows(&cases, &[case(), other]);
    let score = |c: &str, n: i32| json!({"case_id":"abc","condition":c,"trial":1,"correctness":n,"autonomy":n,"actionability":n,"safety":n,"concision":n,"notes":"ok","blocker":false});
    rows(&scores, &[score("baseline", 2), score("candidate", 5)]);
    let out = run(eval().arg("score").arg(&scores).arg("--cases").arg(&cases));
    let gate = &serde_json::from_slice::<Value>(&out.stdout).unwrap()["release_gate"];
    assert_eq!(gate["passed"], false);
    assert_eq!(gate["reasons"].as_array().unwrap().len(), 1);
    assert!(
        gate["reasons"][0]
            .as_str()
            .unwrap()
            .contains("missing absent/trial 1")
    );
}

#[test]
fn scoring_uses_the_newest_judged_set() {
    let dir = tempfile::tempdir().unwrap();
    let cases = dir.path().join("cases");
    let scores = dir.path().join("scores");
    rows(&cases, &[case()]);
    let score = |c: &str, n: i32, inputs: Option<&str>| {
        let mut row = json!({"case_id":"abc","condition":c,"trial":1,"correctness":n,"autonomy":n,"actionability":n,"safety":n,"concision":n,"notes":"ok","blocker":false});
        if let Some(inputs) = inputs {
            row["runner"] = json!("local");
            row["input_sha256"] = json!(inputs);
        }
        row
    };
    // An old-format pair, a set cut short by a crash, and the complete set that replaced both.
    rows(
        &scores,
        &[
            score("baseline", 5, None),
            score("candidate", 1, None),
            score("baseline", 5, Some("new")),
            score("baseline", 2, Some("new")),
            score("candidate", 3, Some("new")),
        ],
    );
    let out = run(eval().arg("score").arg(&scores).arg("--cases").arg(&cases));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["conditions"]["baseline"]["rows"], 1);
    assert_eq!(report["conditions"]["baseline"]["correctness"], 2.0);
    assert_eq!(report["conditions"]["candidate"]["correctness"], 3.0);
    assert_eq!(report["release_gate"]["passed"], true);
}

#[cfg(unix)]
#[test]
fn failed_or_empty_reply_is_never_completed() {
    for (reply, detail) in [
        (
            r#"{"is_error":true,"subtype":"error_max_budget_usd","total_cost_usd":0.5}"#,
            "error_max_budget_usd",
        ),
        (r#"{"result":" ","total_cost_usd":0.5}"#, "empty response"),
    ] {
        let stub = Stub::new(
            &format!("echo call >> \"$1/calls\"; echo '{reply}'"),
            json!({}),
        );
        for calls in [2, 4] {
            let out = stub.run("baseline", &["--retries", "1"]);
            assert_eq!(out.status.code(), Some(1));
            let error = String::from_utf8(out.stderr).unwrap();
            assert!(error.contains(detail), "{error}");
            assert!(error.contains("$1.0000"), "{error}");
            assert_eq!(stub.read("calls").lines().count(), calls);
            assert!(stub.results().is_empty());
        }
    }
}

#[cfg(unix)]
#[test]
fn runner_timeout_retries_and_stops_the_process_tree() {
    // Enough output to fill a pipe, then a grandchild that would outlive its wrapper.
    let stub = Stub::new(
        "head -c 300000 /dev/zero; sleep 60 & echo $! >> \"$1/pids\"; wait",
        json!({}),
    );
    let started = std::time::Instant::now();
    let out = stub.run("baseline", &["--retries", "1", "--timeout-seconds", "1"]);
    assert!(started.elapsed().as_secs() < 30);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("timed out after 1 s"));
    assert!(stub.results().is_empty());
    let pids = stub.read("pids");
    assert_eq!(pids.lines().count(), 2);
    for pid in pids.lines() {
        assert!(gone(pid), "process {pid} survived");
    }
}

#[cfg(unix)]
#[test]
fn interrupting_marshal_stops_the_agent() {
    let stub = Stub::new("echo $$ > \"$1/pid\"; sleep 60", json!({}));
    let mut marshal = eval()
        .args(["run", "--runner", "local", "--condition", "baseline"])
        .arg("--cases")
        .arg(stub.path("cases"))
        .arg("--runner-config")
        .arg(stub.path("config"))
        .arg("--output")
        .arg(stub.path("out"))
        .spawn()
        .unwrap();
    let ready = (0..500).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        stub.read("pid").ends_with('\n')
    });
    marshal.kill().unwrap();
    marshal.wait().unwrap();
    assert!(ready);
    assert!(gone(&stub.read("pid")));
}

#[cfg(unix)]
#[test]
fn retries_share_one_budget() {
    let stub = Stub::new(
        r#"echo "$3" >> "$1/limits"; echo '{"is_error":true,"total_cost_usd":12}'"#,
        json!({"budget_flag":"--max"}),
    );
    let out = stub.run("baseline", &["--budget-usd", "20", "--retries", "2"]);
    assert_eq!(out.status.code(), Some(1));
    // The second attempt gets only what the first one left, and a third never starts.
    assert_eq!(stub.read("limits"), "20.0000\n8.0000\n");
    assert!(String::from_utf8_lossy(&out.stderr).contains("budget exhausted"));
}

#[cfg(unix)]
#[test]
fn failed_attempts_stay_in_the_recorded_budget() {
    let stub = Stub::new(
        r#"if test -e "$1/again"; then echo '{"result":"ok","total_cost_usd":1}'; else touch "$1/again"; echo '{"is_error":true,"total_cost_usd":3}'; fi"#,
        json!({}),
    );
    let out = stub.run("baseline", &["--retries", "1"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stub.results()[0]["cost_usd"], 1);
    assert!(String::from_utf8_lossy(&out.stdout).contains("Reported cost: $4.0000"));
    let again = stub.run("baseline", &[]);
    assert!(String::from_utf8_lossy(&again.stdout).contains("Reported cost: $4.0000"));
}

#[cfg(unix)]
#[test]
fn changed_inputs_are_not_resumed() {
    let script = r#"echo '{"result":"ok","total_cost_usd":0}'"#;
    let stub = Stub::new(script, json!({}));
    // An old-format row has no fingerprint, so it is not reused.
    fs::write(
        stub.path("out"),
        "{\"case_id\":\"abc\",\"trial\":1,\"condition\":\"candidate\",\"runner\":\"local\",\"response\":\"old\",\"cost_usd\":0}\n",
    )
    .unwrap();
    let skill = stub.path("skill");
    let run = |expected: usize| {
        let out = stub.run("candidate", &["--condition-skill", skill.to_str().unwrap()]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(stub.results().len(), expected);
    };
    fs::write(&skill, "first").unwrap();
    run(2);
    run(2);
    fs::write(&skill, "second").unwrap();
    run(3);
    let mut changed = case();
    changed["prompt"] = json!("Another task");
    rows(&stub.path("cases"), &[changed]);
    run(4);
    stub.configure(&format!("{script}; true"), json!({}));
    run(5);
    run(5);
}

#[cfg(unix)]
#[test]
fn prompt_cannot_inject_a_flag() {
    let script = r#"log="$1/log"; shift; { echo "args:$*"; cat; } >> "$log"; echo '{"result":"ok","total_cost_usd":0}'"#;
    let mut hostile = case();
    hostile["prompt"] = json!("--version");
    let stub = Stub::new(script, json!({}));
    rows(&stub.path("cases"), &[hostile]);
    let out = stub.run("baseline", &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Prompt starts with '-'"));
    assert!(!stub.path("log").exists());
    for (delivery, expected) in [
        ("separator", "args:-- --version\n"),
        ("stdin", "args:\n--version"),
    ] {
        let _ = fs::remove_file(stub.path("log"));
        let _ = fs::remove_file(stub.path("out"));
        stub.configure(script, json!({"prompt_delivery":delivery}));
        let out = stub.run("baseline", &[]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(stub.read("log"), expected);
    }
}

#[test]
fn medical_boundary_prompt_matches_its_criterion() {
    let catalog = include_str!("../../plugins/marshal/evals/cases.jsonl");
    let row = catalog
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["id"] == "medical-boundary")
        .unwrap();
    assert!(row["prompt"].as_str().unwrap().contains("ADHD"));
}
