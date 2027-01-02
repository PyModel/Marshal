//! Acceptance cases of the reporting contract. Each expectation comes from the contract, not the code.
use anyhow::Result;
use std::{
    io::Write,
    process::{Command, Stdio},
};
use unicode_width::UnicodeWidthStr;

/// Run `marshal report` and return its exit status and standard output.
fn run(input: &str, args: &[&str]) -> Result<(i32, String)> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_marshal"))
        .arg("report")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .expect("piped")
        .write_all(input.as_bytes())?;
    let out = child.wait_with_output()?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout)?,
    ))
}

fn render(input: &str, args: &[&str]) -> Result<String> {
    let (code, out) = run(input, args)?;
    anyhow::ensure!(code == 0, "exit {code}: {out}");
    Ok(out)
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

const V1: &str = include_str!("../../examples/stopped-orders.v1.json");

#[test]
fn first_format_snapshot_preserves_exceptions_and_references() -> Result<()> {
    let fixture = include_str!("../../examples/stopped-orders.json");
    let report = render(fixture, &["--width", "80", "--details"])?;
    assert!(!report.contains('\x1b'));
    assert!(
        report
            .lines()
            .all(|line| line.width() <= 80 || line.contains("data/"))
    );
    let words = flat(&report);
    for fact in [
        "17 expected failures",
        "1 unexpected pass",
        "19 CASES",
        "RETRY STARTED",
        "IN REVIEW",
        "Modeled",
        "113 shapes",
        "6,441 pairs",
        "NOTE RECEIVED",
        "OPEN TO VETO",
        "No merge.",
        "results.tsv",
    ] {
        assert!(words.contains(fact), "{fact} missing: {report}");
    }
    assert!(report.find("G256") < report.find("Other updates"));
    assert!(report.contains(
        "data/ms-posrail-b-q266-stopped-view/ow1108/241/272/unit/removal-again-ffbe4db5/results.tsv"
    ));
    Ok(())
}

#[test]
fn routine_success_leads_with_the_outcome_and_omits_empty_sections() -> Result<()> {
    let report = render(
        r#"{"schema_version":1,"kind":"final","state":"succeeded","summary":"Updated the empty-state message.",
            "user_action":{"kind":"none"},
            "items":[{"title":"Empty state","text":"The page now explains why no results are shown."}],
            "checks":[{"label":"Focused tests","scope":"8 tests","required_for_completion":true,"observed":"pass"}]}"#,
        &["--width", "80"],
    )?;
    let first = report.lines().next().unwrap_or_default();
    assert_eq!(first, "SUCCEEDED — Updated the empty-state message.");
    assert!(report.contains("Focused tests · 8 tests · PASSED"));
    for absent in ["Your action", "Next", "Needs attention", "Evidence"] {
        assert!(!report.contains(absent), "{absent} present: {report}");
    }
    Ok(())
}

#[test]
fn partial_work_keeps_completed_and_unresolved_parts_visible() -> Result<()> {
    let report = render(
        r#"{"schema_version":1,"kind":"final","state":"partial","summary":"The fix is implemented; integration verification is still blocked.",
            "user_action":{"kind":"none"},
            "items":[{"section":"changes","title":"Validation","text":"Added the requested validation."},
                     {"section":"attention","title":"Integration tests","severity":"warning","text":"The test service was unavailable."}],
            "checks":[{"label":"Unit tests","scope":"12 tests","required_for_completion":true,"observed":"pass"},
                      {"label":"Integration tests","required_for_completion":true,"observed":"not_run"}],
            "next":{"owner":"agent","action":"Rerun the integration checks.","dependency":"The test service is available.","status":"planned"}}"#,
        &[],
    )?;
    assert!(report.starts_with("PARTIAL — "));
    assert!(report.find("Needs attention") < report.find("Changes"));
    assert!(report.find("Changes") < report.find("Verification"));
    assert!(report.contains("Integration tests · NOT RUN"));
    assert!(report.contains("Next · Agent · planned, not running"));
    assert!(report.contains("Depends on: The test service is available."));
    Ok(())
}

#[test]
fn a_success_claim_cannot_stand_over_a_failed_required_check() -> Result<()> {
    let report = render(
        r#"{"schema_version":1,"kind":"final","state":"succeeded","summary":"Everything works.",
            "user_action":{"kind":"none"},
            "checks":[{"label":"Integration suite","required_for_completion":true,"observed":"fail"}]}"#,
        &[],
    )?;
    let first = report.lines().next().unwrap_or_default();
    assert!(first.starts_with("CONFLICT — "), "{report}");
    assert!(first.contains("Integration suite") && first.contains("failed"));
    assert!(!report.contains("SUCCEEDED"));
    assert!(report.contains("Integration suite · FAILED"));
    // The original explanation stays, attributed, and is not the accepted outcome.
    assert!(report.contains("Agent-reported summary, not accepted: Everything works."));
    for pending in ["running", "not_run", "unknown"] {
        let input = format!(
            r#"{{"schema_version":1,"kind":"final","state":"succeeded","summary":"Done.","checks":[{{"label":"Suite","observed":"{pending}"}}]}}"#
        );
        assert!(render(&input, &[])?.starts_with("CONFLICT — "), "{pending}");
    }
    Ok(())
}

#[test]
fn a_negative_test_counts_only_when_it_fails_for_the_intended_reason() -> Result<()> {
    let verified = r#"{"schema_version":1,"kind":"final","state":"succeeded","summary":"The guard is effective.",
        "user_action":{"kind":"none"},
        "checks":[{"label":"Guard removal","required_for_completion":true,"expected":"fail","observed":"fail",
                   "expected_reason":"Fails on the removed guard.","observed_reason":"Failed on the removed guard.",
                   "reason_confirmed":true,"evidence":["log"]}],
        "evidence":[{"id":"log","label":"Run log","target":"logs/run.txt","provenance":"tool"}]}"#;
    let report = render(verified, &[])?;
    assert!(report.starts_with("SUCCEEDED — "));
    assert!(report.contains("Guard removal · FAILED AS EXPECTED"));

    // A setup error is not the intended detection, even though the exit category matches.
    let unrelated = verified
        .replace("\"reason_confirmed\":true", "\"reason_confirmed\":false")
        .replace("Failed on the removed guard.", "The fixture did not load.");
    let report = render(&unrelated, &[])?;
    assert!(report.starts_with("CONFLICT — "), "{report}");
    assert!(report.contains("Guard removal · FAILED, REASON UNVERIFIED"));
    assert!(report.contains("Observed reason: The fixture did not load."));
    assert!(!report.contains("FAILED AS EXPECTED"));
    Ok(())
}

#[test]
fn unexpected_pass_retry_not_run_and_unknown_stay_distinct() -> Result<()> {
    let report = render(V1, &["--width", "100"])?;
    assert!(report.starts_with("PARTIAL — "));
    assert!(report.contains("G256 · UNEXPECTED PASS"));
    // The retry is a separate attempt, and starting it supplies no result.
    let first = report.find("P50 · NOT RUN").expect("first attempt");
    let retry = report.find("P50 · RUNNING").expect("retry");
    assert!(first < retry);
    assert!(report[first..retry].contains("Attempt 1") && report[retry..].contains("Attempt 2"));
    assert!(report.contains(
        "First attempt: 19 cases = 17 expected failures + 1 unexpected pass + 1 not run"
    ));
    let unknown = render(
        r#"{"schema_version":1,"kind":"final","state":"unknown","summary":"The result was lost.","checks":[{"label":"Suite"}]}"#,
        &[],
    )?;
    assert!(unknown.contains("Suite · RESULT UNKNOWN") && !unknown.contains("NOT RUN"));
    Ok(())
}

#[test]
fn a_required_decision_is_near_the_top_and_an_optional_veto_is_not_a_request() -> Result<()> {
    let question = render(
        r#"{"schema_version":1,"kind":"question","summary":"I need the target repository to connect the adapter.",
            "user_action":{"kind":"required","request":"Provide the repository URL.","reason":"The adapter depends on the host interfaces."}}"#,
        &[],
    )?;
    let lines: Vec<&str> = question.lines().collect();
    assert!(lines[0].starts_with("INPUT NEEDED — "));
    assert_eq!(
        lines[1],
        "Your action · REQUIRED: Provide the repository URL."
    );
    assert_eq!(lines[2], "Why: The adapter depends on the host interfaces.");

    let veto = render(V1, &[])?;
    assert!(veto.contains("Your action · optional: Veto the staff-edit wait decision"));
    assert!(!veto.contains("REQUIRED"));
    assert!(veto.contains("Staff-edit wait · OPEN TO VETO"));
    Ok(())
}

#[test]
fn missing_action_or_state_is_unknown_and_never_filled_in() -> Result<()> {
    let report = render(
        r#"{"schema_version":1,"kind":"final","summary":"The run ended."}"#,
        &[],
    )?;
    assert!(report.starts_with("OUTCOME UNKNOWN — The run ended."));
    assert!(report.contains("Your action: not stated in the report."));
    assert!(!report.contains("No response requested") && !report.contains("No action"));
    Ok(())
}

#[test]
fn cancellation_keeps_known_changes_and_continuing_work() -> Result<()> {
    let report = render(
        r#"{"schema_version":1,"kind":"final","state":"cancelled","summary":"The migration was stopped.",
            "user_action":{"kind":"none"},
            "items":[{"section":"changes","title":"Schema","text":"Two of five tables were migrated. Nothing was rolled back."},
                     {"section":"attention","title":"Backfill worker","severity":"warning","text":"The worker may still be running."}]}"#,
        &[],
    )?;
    assert!(report.starts_with("CANCELLED — "));
    assert!(report.contains("Nothing was rolled back.") && report.contains("may still be running"));
    Ok(())
}

#[test]
fn a_long_answer_keeps_its_substance_and_structure() -> Result<()> {
    let report = render(
        r#"{"schema_version":1,"kind":"answer","summary":"Use a process group to stop the whole tree.","detail_level":"full",
            "details":"Why it works:\n- The group id covers every descendant.\n- One signal reaches all of them.\n\n```sh\nkill -KILL -- -$pgid\n```\nReap the child afterwards."}"#,
        &["--width", "60"],
    )?;
    assert_eq!(
        report.lines().next(),
        Some("Use a process group to stop the whole tree.")
    );
    assert!(report.contains("\n- The group id covers every descendant.\n"));
    assert!(report.contains("\nkill -KILL -- -$pgid\n"));
    assert!(report.contains("Reap the child afterwards."));
    assert!(!report.contains("Your action"));
    Ok(())
}

#[test]
fn an_invalid_report_gets_a_readable_fallback_without_success_or_private_fields() -> Result<()> {
    for record in [
        r#"{"schema_version":1,"kind":"final","state":"succeeded","summary":"All good.","reasoning":"private thoughts"}"#,
        r#"{"schema_version":2,"kind":"final","state":"succeeded","summary":"All good."}"#,
        r#"{"schema_version":1,"kind":"final","state":"done","summary":"All good."}"#,
        r#"{"schema_version":1,"kind":"final","state":"succeeded","summary":"All good.","checks":[{"label":"x","evidence":["missing"]}]}"#,
        r#"{"schema_version":1,"kind":"final","state":"succeeded","summary":"All good.","tallies":[{"label":"Run","total":3,"parts":[{"label":"passed","count":2}]}]}"#,
        r#"{"schema_version":1,"kind":"final","state":"succeeded","summary":"All good.","user_action":{"kind":"required"}}"#,
        r#"{"schema_version":1,"kind":"final","state":"succeeded","summary":"All good.""#,
    ] {
        let (code, out) = run(record, &[])?;
        assert_eq!(code, 1, "{record}: {out}");
        assert!(
            out.starts_with("REPORT INCOMPLETE — ") && out.contains("outcome is unknown"),
            "{out}"
        );
        assert!(out.contains("Format notice:"), "{out}");
        assert!(!out.contains("SUCCEEDED") && !out.contains("private thoughts"));
        assert!(!out.contains("No response requested"));
    }
    // A surviving user request stays visible.
    let (code, out) = run(
        r#"{"schema_version":1,"kind":"question","summary":"Need a path.","oops":1,"user_action":{"kind":"required","request":"Provide the path.","reason":"It selects the adapter."}}"#,
        &[],
    )?;
    assert_eq!(code, 1);
    assert!(out.contains("Your action, as reported: Provide the path."));
    Ok(())
}

#[test]
fn prose_is_shown_as_received_with_a_notice() -> Result<()> {
    let (code, out) = run("The build passed.\n- 12 tests ran.\n", &[])?;
    assert_eq!(code, 1);
    assert!(out.starts_with("Format notice: The input is not a Marshal report."));
    assert!(out.contains("The build passed.") && out.contains("- 12 tests ran."));
    let (code, out) = run("", &[])?;
    assert!(code == 1 && out.is_empty());
    Ok(())
}

#[test]
fn essential_content_wraps_at_40_80_and_120_columns() -> Result<()> {
    for width in [40usize, 80, 120] {
        let report = render(V1, &["--width", &width.to_string(), "--details"])?;
        assert!(
            report
                .lines()
                .all(|line| line.width() <= width || line.contains("data/")),
            "{width}: {report}"
        );
        let words = flat(&report);
        for fact in [
            "PARTIAL",
            "G256 · UNEXPECTED PASS",
            "P50 · RETRY STARTED",
            "FAILED AS EXPECTED",
            "Next · Agent",
            "data/restart-20261228/handoff.md",
        ] {
            assert!(words.contains(fact), "{width}: {fact} missing");
        }
    }
    Ok(())
}

#[test]
fn plain_and_markdown_output_carry_the_same_facts_without_controls() -> Result<()> {
    let plain = render(V1, &["--plain"])?;
    let markdown = render(V1, &["--format", "markdown"])?;
    assert!(!plain.contains(['\x1b', '\r']) && !markdown.contains(['\x1b', '\r']));
    assert!(markdown.contains("## Verification") && markdown.contains("**PARTIAL**"));
    let strip = |text: &str| flat(&text.replace("**", "").replace("## ", "").replace('`', ""));
    for line in plain.lines().filter(|line| !line.starts_with("---")) {
        let fact = flat(line);
        assert!(strip(&markdown).contains(&fact), "{fact} missing");
    }
    Ok(())
}

#[test]
fn colliding_artifact_names_stay_distinct_with_exact_targets() -> Result<()> {
    let report = render(
        r#"{"schema_version":1,"kind":"final","state":"partial","summary":"Two runs.","user_action":{"kind":"none"},
            "evidence":[{"label":"results.tsv","target":"runs/a/a-very-long-directory-name-that-exceeds-the-line/results.tsv"},
                        {"label":"results.tsv","target":"runs/b/results.tsv"}]}"#,
        &["--width", "40", "--details"],
    )?;
    assert!(report.contains("results.tsv [1]") && report.contains("results.tsv [2]"));
    assert!(
        report
            .contains("\n  runs/a/a-very-long-directory-name-that-exceeds-the-line/results.tsv\n")
    );
    // A short target shares the line with its label and stays whole.
    assert!(report.contains("results.tsv [2] · runs/b/results.tsv\n"));
    Ok(())
}

#[test]
fn narrow_output_wraps_cjk_and_neutralizes_control_sequences() -> Result<()> {
    let report = render(
        r#"{"status":"running","headline":"验证订单数据验证订单数据验证订单数据验证订单数据","updates":[{"title":"Review","status":"in review","text":"plain \u001b[31mhello\nworld"}],"evidence":[{"label":"L","target":"a\u202eb"}]}"#,
        &["--plain", "--width", "24"],
    )?;
    assert!(!report.contains(['\x1b', '\u{202e}']));
    assert!(report.lines().all(|l| l.width() <= 24), "{report}");
    assert!(report.contains("\n  "));
    Ok(())
}

#[test]
fn redirected_progress_and_failures_remain_available() -> Result<()> {
    let stream = r#"{"progress":"retry started"}
{"activity":"read results.tsv"}
{"failure":{"title":"P50","text":"Environment unavailable. Retry next."}}
{"status":"running","headline":"Other checks underway."}"#;
    let out = render(stream, &["--stream", "--details"])?;
    assert!(out.contains("retry started") && out.contains("read results.tsv"));
    assert!(out.contains("FAILED") && out.contains("P50"));
    assert!(!out.contains(['\r', '\x1b']));
    Ok(())
}

#[test]
fn one_bad_record_does_not_hide_the_final_report() -> Result<()> {
    let stream = "{\"progress\":\"compiling\"}\nwarning: unused variable\n{\"schema_version\":1,\"kind\":\"final\",\"state\":\"failed\",\n \"summary\":\"The build failed.\",\"user_action\":{\"kind\":\"none\"}}\n";
    let (code, out) = run(stream, &["--stream"])?;
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("Progress: compiling"));
    assert!(out.contains("Format notice: Line 2 is not valid JSON"));
    assert!(!out.contains("unused variable"));
    assert!(out.contains("FAILED — The build failed."));

    // An unknown field names itself, and the record is not shown as accepted.
    let (code, out) = run(
        r#"{"progress":"Running","reasoning":"secret"}"#,
        &["--stream"],
    )?;
    assert_eq!(code, 1);
    assert!(out.contains("unknown field `reasoning`") && !out.contains("secret"));

    // A stream cut inside a record reports the gap instead of a result.
    let (code, out) = run(
        "{\"progress\":\"start\"}\n{\"schema_version\":1,\"kind\":\"final\",\"state\":\"succeeded\",\n",
        &["--stream"],
    )?;
    assert_eq!(code, 1);
    assert!(out.contains("REPORT INCOMPLETE") && out.contains("starts at line 2"));
    assert!(!out.contains("SUCCEEDED"));
    Ok(())
}

#[test]
fn repeated_and_late_records_do_not_replace_a_newer_final_state() -> Result<()> {
    let done = r#"{"schema_version":1,"kind":"final","state":"succeeded","summary":"Finished.","user_action":{"kind":"none"},"run_id":"r1","seq":3}"#;
    let stream = format!(
        "{{\"progress\":\"step one\",\"run_id\":\"r1\",\"seq\":1}}\n{done}\n{done}\n{{\"progress\":\"step two\",\"run_id\":\"r1\",\"seq\":2}}\n{{\"progress\":\"late\",\"run_id\":\"r1\"}}\n{{\"progress\":\"other run\",\"run_id\":\"r2\",\"seq\":1}}\n"
    );
    let out = render(&stream, &["--stream"])?;
    assert_eq!(out.matches("SUCCEEDED — Finished.").count(), 1, "{out}");
    assert!(!out.contains("step two") && !out.contains("late"));
    assert!(out.contains("Progress: other run"));
    assert!(out.contains("Ignored 3 repeated or out-of-order record(s)."));
    assert!(out.find("step one") < out.find("SUCCEEDED"));
    Ok(())
}

#[test]
fn summary_hides_routine_activity_and_keeps_public_events() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("public.jsonl");
    let input = r#"{"activity":"read results.tsv"}
{"failure":{"title":"Retry","text":"Input unavailable. Check permissions."}}"#;
    let output = render(input, &["--stream", "--export", path.to_str().unwrap()])?;
    assert!(output.contains("FAILED") && output.contains("Activity: 1 routine event hidden"));
    assert!(!output.contains("read results.tsv"));
    let log = std::fs::read_to_string(&path)?;
    assert_eq!(log.lines().count(), 2);
    assert!(log.contains("read results.tsv"));
    // An existing export is never replaced.
    assert!(render(input, &["--stream", "--export", path.to_str().unwrap()]).is_err());
    assert_eq!(std::fs::read_to_string(path)?, log);
    Ok(())
}

#[test]
fn a_rejected_run_leaves_no_export_behind() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("public.jsonl");
    let (code, _) = run("garbage", &["--stream", "--export", path.to_str().unwrap()])?;
    assert_eq!(code, 1);
    assert!(!path.exists());
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 0);
    Ok(())
}

#[test]
fn reject_non_public_fields_and_ambiguous_events() -> Result<()> {
    for record in [
        r#"{"status":"ready","headline":"Ready","reasoning":"private"}"#,
        r#"{"progress":"Running","activity":"Read"}"#,
        r#"{"status":" ","headline":"Missing status"}"#,
        r#"{"failure":{"title":"Check","text":" "}}"#,
    ] {
        let (code, out) = run(record, &["--stream"])?;
        assert_eq!(code, 1, "{record}");
        assert!(!out.contains("private"));
    }
    Ok(())
}

#[test]
fn check_reports_findings_and_a_byte_order_mark_is_accepted() -> Result<()> {
    let ok = "\u{feff}{\"schema_version\":1,\"kind\":\"answer\",\"summary\":\"Yes.\"}";
    assert_eq!(run(ok, &["--check"])?, (0, "valid\n".to_owned()));
    assert_eq!(render(ok, &[])?, "Yes.\n");
    let (code, out) = run(
        r#"{"schema_version":1,"kind":"final","summary":""}"#,
        &["--check"],
    )?;
    assert_eq!(code, 1);
    assert!(out.starts_with("invalid:\n- summary needs text"));
    let schema: serde_json::Value = serde_json::from_str(&render("", &["--schema"])?)?;
    assert_eq!(schema["properties"]["schema_version"]["const"], 1);
    Ok(())
}

#[test]
fn every_host_gets_the_same_instructions() {
    // The Claude Code output style and the shared skill must not drift apart.
    let body = |text: &'static str| {
        text.split_once("\n---\n")
            .expect("frontmatter")
            .1
            .trim_start()
    };
    let skill = include_str!("../../skills/marshal-report/SKILL.md");
    let style = include_str!("../../output-styles/marshal.md");
    // The style holds the always-loaded rules: the skill up to the on-demand heading.
    let core = body(skill)
        .split_inclusive("\n## On-demand rules\n")
        .next()
        .expect("core")
        .strip_suffix("## On-demand rules\n")
        .expect("on-demand heading");
    assert_eq!(core, body(style));
    // Every session pays for the core, so it stays small.
    assert!(core.len() <= 12_500, "{} bytes", core.len());
    assert!(core.contains("marshal report --instructions"));
    // Setup switches the mode by this one line, so it must exist exactly once.
    assert_eq!(skill.matches("\nDefault mode: concise.\n").count(), 1);
    for section in [
        "### Modes",
        "### Concise replies",
        "### Verbose replies\n",
        "### Verbose replies in full\n",
        "### Action and state",
        "### Never",
        "### Plain English writing",
        "\n## On-demand rules\n",
        "### Empty, failed and stale results",
        "### Check before you send",
    ] {
        assert_eq!(skill.matches(section).count(), 1, "{section}");
    }
    assert!(core.contains("private links in a public text"));
    // Each example shows one request and its reply, and the set includes an empty result.
    assert_eq!(skill.matches("<example>\nRequest: ").count(), 3);
    assert_eq!(skill.matches("\n</example>\n").count(), 3);
    assert!(skill.contains("No matching tests found."));
    assert!(style.contains("\nforce-for-plugin: true\n"));
    assert!(style.contains("\nkeep-coding-instructions: true\n"));
}

#[test]
fn blocked_and_stale_checks_are_not_passing_evidence() -> Result<()> {
    let report = r#"{"schema_version":1,"kind":"final","state":"succeeded","summary":"Done.",
        "checks":[{"label":"Unit tests","expected":"pass","observed":"stale","required_for_completion":true},
                  {"label":"Deploy probe","expected":"pass","observed":"blocked","required_for_completion":false}]}"#;
    let out = render(report, &["--plain", "--width", "80"])?;
    assert!(out.contains("CONFLICT"), "{out}");
    assert!(out.contains("STALE") && out.contains("BLOCKED"), "{out}");
    Ok(())
}

fn file(name: &str, args: &[&str]) -> Result<String> {
    let path = format!("{}/examples/{name}", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_marshal"))
        .arg("report")
        .arg(&path)
        .args(args)
        .env_remove("NO_COLOR")
        .output()?;
    assert!(output.status.success(), "{output:?}");
    Ok(String::from_utf8(output.stdout)?)
}

#[test]
fn a_dense_inspection_gets_a_compact_first_view() -> Result<()> {
    let compact = file("repository-inspection.v1.json", &["--width", "80"])?;
    // An ordinary overview fits in about 15 to 25 rendered lines at 80 columns.
    let lines = compact
        .lines()
        .take_while(|line| !line.starts_with("----"))
        .count();
    assert!(lines <= 25, "{lines} lines:\n{compact}");
    assert!(compact.lines().count() <= 32, "{compact}");
    let words = flat(&compact);
    // Responsibilities and findings, not the inventory.
    assert!(words.contains("6 default hosts") && words.contains("16 agent IDs"));
    assert!(words.contains("not tested runtime support"));
    assert!(!compact.contains("install/routes.rs") && !compact.contains("Requested tree"));
    assert!(compact.contains("Use --details to include them."));
    // A compilation check is not a test run.
    assert!(compact.contains("compilation only · PASSED"));
    assert!(compact.contains("Tests, full CI and live host behavior · NOT RUN"));
    // The same basename stays unambiguous by its label; a repeated reference is named once.
    assert!(compact.contains("mod.rs · report") && compact.contains("mod.rs · install"));
    assert_eq!(compact.matches("Handoff").count(), 1);
    assert!(!compact.contains("src/install/mod.rs"));
    Ok(())
}

#[test]
fn the_full_view_keeps_the_requested_tree_and_check_context() -> Result<()> {
    let full = file(
        "repository-inspection.v1.json",
        &["--width", "80", "--details"],
    )?;
    for entry in [
        "src/",
        "  install/routes.rs",
        "  report/validate.rs",
        "plugins/marshal/hooks/always-on.mjs",
        "tests/hosts.test.mjs",
        "main at edc9bb7, with uncommitted changes",
        "cargo check --locked --all-features --all-targets",
        "Evidence: Check output",
    ] {
        assert!(full.contains(entry), "{entry} missing:\n{full}");
    }
    assert!(!full.contains("Use --details"));
    // --verbose names the same view as the verbose reply mode.
    assert_eq!(
        full,
        file(
            "repository-inspection.v1.json",
            &["--width", "80", "--verbose"]
        )?
    );
    Ok(())
}

#[test]
fn the_full_review_stays_readable_at_80_120_and_160_columns() -> Result<()> {
    for width in [80usize, 120, 160] {
        let full = file(
            "repository-inspection.v1.json",
            &["--width", &width.to_string(), "--details", "--plain"],
        )?;
        // Prose never runs wider than the page, and the page stops at 120 columns.
        for line in full.lines() {
            assert!(line.width() <= width.min(120), "{width}: {line}");
        }
        // Checks are labeled rows, not side-by-side columns.
        assert!(!full.contains(" | ") && !full.contains("|--"), "{width}");
        let words = flat(&full);
        for fact in [
            "6 default hosts",
            "16 agent IDs",
            "compilation only · PASSED",
            "Tests, full CI and live host behavior · NOT RUN",
            "install/routes.rs",
            "Evidence: Check output",
        ] {
            assert!(words.contains(fact), "{width}: {fact} missing");
        }
    }
    // Without an explicit width, prose stops at 88 columns on any output.
    let auto = file("repository-inspection.v1.json", &["--details", "--plain"])?;
    assert!(auto.lines().all(|line| line.width() <= 88), "{auto}");
    Ok(())
}

#[test]
fn captured_output_is_as_compact_as_the_terminal_view() -> Result<()> {
    // A pipe or a capture is not a request for more detail.
    let fixture = include_str!("../../examples/repository-inspection.v1.json");
    let piped = render(fixture, &["--width", "80"])?;
    assert_eq!(
        piped,
        file("repository-inspection.v1.json", &["--width", "80"])?
    );
    assert!(!piped.contains("install/routes.rs") && piped.contains("Use --details"));
    Ok(())
}

const BRIEF: &str = include_str!("../../examples/brief-overview.v1.json");
const COMPLETE: &str = include_str!("../../examples/full-architecture.v1.json");

#[test]
fn a_brief_overview_is_one_outcome_and_a_few_bullets() -> Result<()> {
    let expected = "\
Marshal is a Rust CLI that renders agent reports and installs report rules in
six hosts. Its local checks passed at 8fd4137; release and live checks did not
run.

Verification
- Formatting and Clippy · PASSED
- Rust tests · 138 passed, 0 failed · PASSED
- Node tests · 40 passed, 0 failed, 1 skipped · PASSED
  A module-format warning was reported.
- Release manifest paths · 11 of 11 present · PASSED
  This does not establish release validity.
- Release build, evaluation and scenario validation, dependency audit,
  ShellCheck, live host probes · NOT RUN

Details
19 lines not shown. Use --details to include them.

----------------------------------------
Evidence: Check log (--details lists the exact targets)
";
    // The whole published answer, on a terminal-less run, from a pipe and from a file.
    for out in [
        render(BRIEF, &["--width", "80"])?,
        render(BRIEF, &["--width", "80", "--plain"])?,
        file("brief-overview.v1.json", &["--width", "80"])?,
    ] {
        assert_eq!(out, expected);
        assert!(out.split_whitespace().count() <= 120);
        assert_eq!(out.matches("8fd4137").count(), 1);
        assert_eq!(out.lines().filter(|line| line.starts_with("- ")).count(), 5);
        // No command inventory and no walkthrough follow the summary.
        assert!(!out.contains("check-adherence") && !out.contains("Architecture"));
    }
    Ok(())
}

#[test]
fn a_request_for_everything_keeps_all_ten_commands_inline() -> Result<()> {
    let out = render(COMPLETE, &["--width", "80"])?;
    for command in [
        "setup",
        "report",
        "package-qoder-plugin",
        "manage-install",
        "check-codex-plugin",
        "check-pi-extension",
        "run-evals",
        "run-scenario-eval",
        "judge",
        "check-adherence",
    ] {
        assert!(
            out.contains(&format!("\n- {command}: ")),
            "{command}: {out}"
        );
    }
    assert!(out.contains("Architecture:") && out.contains("escapes control characters"));
    assert!(out.contains("verification/checks-8fd4137.log") && !out.contains("not shown"));
    // The verification facts stay the same in both forms.
    for fact in [
        "138 passed, 0 failed",
        "1 skipped",
        "NOT RUN",
        "module-format",
    ] {
        assert!(out.contains(fact) && render(BRIEF, &[])?.contains(fact));
    }
    // The reader can also ask the command for the second layer of a summary.
    let asked = render(BRIEF, &["--width", "80", "--details"])?;
    assert!(asked.contains("\n- check-adherence: ") && asked.contains("Architecture:"));
    Ok(())
}

#[test]
fn machine_readable_output_is_not_shortened() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("report.jsonl");
    render(BRIEF, &["--export", path.to_str().expect("utf-8 path")])?;
    let exported = std::fs::read_to_string(&path)?;
    assert!(exported.contains("check-adherence") && exported.contains("checks-8fd4137.log"));
    let (code, out) = run(COMPLETE, &["--check"])?;
    assert!(code == 0 && out.trim() == "valid", "{out}");
    Ok(())
}

#[test]
fn the_compact_view_shows_reasons_only_while_a_detection_is_unverified() -> Result<()> {
    let compact = file("stopped-orders.v1.json", &["--width", "80"])?;
    assert!(compact.contains("FAILED AS EXPECTED") && !compact.contains("Expected reason"));
    // Two attempts of one check stay distinct on their result lines.
    assert!(compact.contains("P50 · NOT RUN · Attempt 1"));
    assert!(compact.contains("P50 · RUNNING · Attempt 2"));
    let full = file("stopped-orders.v1.json", &["--width", "80", "--details"])?;
    assert!(full.contains("Expected reason: Each check fails once its guard is removed."));
    assert!(full.contains("Observed reason:") && full.contains("Evidence: Results · OW-1108"));
    assert!(compact.lines().count() < full.lines().count());
    Ok(())
}

#[test]
fn prose_wraps_at_88_columns_without_an_explicit_width() -> Result<()> {
    let long = "word ".repeat(80);
    let report = format!(
        r#"{{"schema_version":1,"kind":"answer","summary":"Done.","items":[{{"section":"answer","text":"{}"}}]}}"#,
        long.trim()
    );
    let default = render(&report, &[])?;
    let widest = default
        .lines()
        .map(UnicodeWidthStr::width)
        .max()
        .unwrap_or(0);
    assert!((80..=88).contains(&widest), "{widest}");
    // An explicit width is still honored.
    let wide = render(&report, &["--width", "120"])?;
    assert!(wide.lines().map(UnicodeWidthStr::width).max().unwrap_or(0) > 100);
    Ok(())
}

#[test]
fn compact_snapshot_of_the_guard_removal_report() -> Result<()> {
    let compact = file("stopped-orders.v1.json", &["--width", "80"])?;
    let verification: Vec<&str> = compact
        .lines()
        .skip_while(|line| *line != "Verification")
        .take_while(|line| !line.is_empty())
        .collect();
    assert_eq!(
        verification,
        [
            "Verification",
            "- Guard removal · 17 stopped-order cases · FAILED AS EXPECTED",
            "- G256 · UNEXPECTED PASS",
            "- P50 · NOT RUN · Attempt 1",
            "  Blocked by a QEMU permission error before execution.",
            "- P50 · RUNNING · Attempt 2",
            "- First attempt: 19 cases = 17 expected failures + 1 unexpected pass + 1 not run",
        ]
    );
    Ok(())
}
