use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn active_turn_violations_retain_turn_id() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("rows.jsonl");
    let response = json!([{"prompt":"start","response":"Sure!"},{"prompt":"normal mode","response":"Great question"}]);
    fs::write(&path,json!({"case_id":"example","condition":"candidate","trial":1,"response":response.to_string()}).to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_marshal"))
        .arg("check-adherence")
        .arg(path)
        .arg("--strict")
        .output()?;
    assert_eq!(output.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["cases"][0]["violations"][0]["turn_id"], "turn-1");
    assert_eq!(report["conditions"]["candidate"]["post_stop_turns"], 1);
    assert_eq!(report["conditions"]["candidate"]["total_violations"], 1);
    Ok(())
}

#[test]
fn unicode_and_carriage_return_split_prose_lines() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("rows.jsonl");
    fs::write(&path,json!({"case_id":"t","trial":1,"response":"Title\rHope this helps\u{2028}Body","condition":"candidate"}).to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_marshal"))
        .arg("check-adherence")
        .arg(path)
        .arg("--strict")
        .output()?;
    assert!(output.status.success(), "{output:?}");
    Ok(())
}

/// Check every response in one run and return the summary with its exit status.
fn check(standard: &[&str], responses: &[&str]) -> (Value, Option<i32>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rows.jsonl");
    let rows: Vec<_> = responses
        .iter()
        .enumerate()
        .map(|(i, text)| {
            json!({"case_id":format!("c{i}"),"condition":"candidate","trial":1,"response":text})
                .to_string()
        })
        .collect();
    fs::write(&path, rows.join("\n")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_marshal"))
        .arg("check-adherence")
        .args(standard)
        .arg("--strict")
        .arg(path)
        .output()
        .unwrap();
    let summary = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
    (summary, output.status.code())
}

/// Each response must produce exactly the listed rules, in report order.
fn expect_rules(standard: &[&str], cases: &[(&str, &[&str])]) {
    let responses: Vec<_> = cases.iter().map(|(text, _)| *text).collect();
    let (summary, _) = check(standard, &responses);
    for ((text, expected), case) in cases.iter().zip(summary["cases"].as_array().unwrap()) {
        let found: Vec<_> = case["violations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["rule"].as_str().unwrap())
            .collect();
        assert_eq!(&found, expected, "{text:?}");
        assert_eq!(case["clean"], expected.is_empty(), "{text:?}");
    }
}

const REPORT: &[&str] = &["--standard", "report"];

fn transcript(prompts: &[&str]) -> String {
    let turns: Vec<_> = prompts
        .iter()
        .map(|prompt| json!({"prompt":prompt,"response":"Great question! Run it."}))
        .collect();
    json!(turns).to_string()
}

fn active_turns(summary: &Value, case: usize) -> Vec<bool> {
    summary["cases"][case]["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|turn| turn["active"].as_bool().unwrap())
        .collect()
}

#[test]
fn stop_phrases_accept_punctuation_and_quotes() {
    for (prompt, stopped) in [
        ("stop adhd mode", true),
        ("Stop ADHD mode.", true),
        ("Stop ADHD mode!", true),
        ("\"stop adhd mode\"", true),
        ("“Normal mode.”", true),
        ("normal mode", true),
        ("Normal mode!", true),
        ("stop adhd mode, and list the files in src", true),
        ("how do I get vim back to normal mode?", false),
        ("where is \"stop adhd mode\" handled?", false),
    ] {
        let (summary, _) = check(&[], &[&transcript(&["start", prompt, "next"])]);
        let active = active_turns(&summary, 0);
        assert_eq!(active, [true, !stopped, !stopped], "{prompt}");
    }
}

#[test]
fn marshal_command_reactivates_checks_after_a_stop() {
    for command in ["/marshal", "/marshal on", "/skill:marshal", "/Marshal ON"] {
        let turns = transcript(&["Stop ADHD mode.", "other work", command, "more work"]);
        let (summary, status) = check(&[], &[&turns]);
        assert_eq!(
            active_turns(&summary, 0),
            [false, false, true, true],
            "{command}"
        );
        assert_eq!(status, Some(1), "{command}");
    }
    let (summary, status) = check(&[], &[&transcript(&["/marshal off", "more work"])]);
    assert_eq!(active_turns(&summary, 0), [false, false]);
    assert_eq!(status, Some(0));
}

#[test]
fn empty_responses_fail_strict_checks_in_both_standards() {
    for (standard, rule) in [
        (&[][..], "no_empty_response"),
        (REPORT, "report-empty-response"),
    ] {
        for text in ["", " \n\t\n "] {
            let (summary, status) = check(standard, &[text]);
            assert_eq!(status, Some(1), "{text:?}");
            assert_eq!(summary["cases"][0]["violations"][0]["rule"], rule);
        }
        let empty_turn = json!([{"prompt":"go","response":""}]).to_string();
        assert_eq!(check(standard, &[&empty_turn]).1, Some(1));
    }
}

#[test]
fn wrapped_items_count_toward_the_list_cap() {
    let wrapped = |count: usize| {
        (1..=count)
            .map(|i| format!("- Item {i} is long\nand wraps here"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let groups = "First:\n- a\n- b\n- c\n- d\nSecond:\n- e\n- f\n- g\n- h";
    expect_rules(
        &[],
        &[
            (&wrapped(9), &["list_cap_five"]),
            (&wrapped(5), &[]),
            (groups, &[]),
            ("- a\n- b\n- c\n\nText.\n\n- d\n- e\n- f", &[]),
        ],
    );
    let (summary, _) = check(&[], &[&wrapped(9)]);
    let found = &summary["cases"][0]["violations"][0];
    assert_eq!(found["match"], "bullet list (9 items, cap 5)");
    assert_eq!(found["line"], 1);
}

#[test]
fn wrapped_closers_and_disguised_openers_are_found() {
    expect_rules(
        &[],
        &[
            (
                "Fixed.\n\nLet me know if you\nneed anything else.",
                &["no_forbidden_closer"],
            ),
            (
                "Fixed.\n\nHope this helps you ship\nthe release.",
                &["no_forbidden_closer"],
            ),
            (
                "Hope this helps is listed in the rubric.\nNext: run it.",
                &[],
            ),
            ("Sure, here is the fix.", &["no_forbidden_opener"]),
            ("## Great question\n\nUse port 1.", &["no_forbidden_opener"]),
            ("Surely the token expired.", &[]),
            ("Sure enough, the token expired.", &[]),
        ],
    );
    let (summary, _) = check(&[], &["Fixed.\n\nLet me know if you\nneed anything else."]);
    let found = &summary["cases"][0]["violations"][0];
    assert_eq!(found["match"], "Let me know if you need anything else");
    assert_eq!(found["line"], 3);
}

#[test]
fn quoted_text_and_literal_page_locations_are_not_violations() {
    expect_rules(
        &[],
        &[
            ("Both charts are on the same page of the PDF.", &[]),
            ("Both charts are on the same page\nof the PDF.", &[]),
            (
                "The teams are on the same page now.",
                &["no_figurative_idiom"],
            ),
            ("The log prints \"Oh no, disk full\" at startup.", &[]),
            ("The log prints “Oh no” at startup.", &[]),
            ("The log prints 'Oh no' at startup.", &[]),
            ("The log prints `Oh no` at startup.", &[]),
            (
                "The log says:\n```\nOh no, disk full\n```\nFree space.",
                &[],
            ),
            (
                "The log says:\n\n> Oh no, disk full\nby the way\n\nFree space.",
                &[],
            ),
            (
                "Don't panic. Oh no, it's full.",
                &["no_emotional_error_filler"],
            ),
            ("Oh no, the disk is full.", &["no_emotional_error_filler"]),
        ],
    );
}

#[test]
fn report_standard_keeps_the_output_contract() {
    let (summary, status) = check(REPORT, &["Sure, done.", "Login works."]);
    assert_eq!(status, Some(1));
    let rules = summary["rules"].as_array().unwrap();
    assert!(
        rules
            .iter()
            .all(|rule| rule.as_str().unwrap().starts_with("report-"))
    );
    let candidate = &summary["conditions"]["candidate"];
    assert_eq!(candidate["rows"], 2);
    assert_eq!(candidate["clean_rows"], 1);
    assert_eq!(candidate["violations_by_rule"]["report-preamble"], 1);
    assert_eq!(check(REPORT, &["Login works."]).1, Some(0));
    // ADHD-only rules do not apply, and an ADHD stop phrase does not switch the standard off.
    let list = "1. a\n2. b\n3. c\n4. d\n5. e\n6. f";
    assert_eq!(check(REPORT, &[list]).1, Some(0));
    let turns = transcript(&["normal mode", "next"]);
    let (summary, _) = check(REPORT, &[&turns]);
    assert_eq!(active_turns(&summary, 0), [true, true]);
}

#[test]
fn report_leads_with_the_outcome() {
    let bad: &[&str] = &["report-preamble"];
    expect_rules(
        REPORT,
        &[
            ("Sure! Port 1 is open.", bad),
            ("Great question. Port 1 is open.", bad),
            ("I'll check the port.", bad),
            ("Let me check the port.", bad),
            ("Here is the summary: port 1 is open.", bad),
            ("\n**Here’s the summary**\n\nPort 1 is open.", bad),
            ("Hello! Port 1 is open.", bad),
            ("Got it. Port 1 is open.", bad),
            ("Port 1 is open.\n\nLet me quote the log.", &[]),
            ("Hello-world now compiles.", &[]),
            ("`Sure!` is a banned opener.", &[]),
            ("```\nSure!\n```\nThe banned opener is above.", &[]),
            ("## Port 1 is open", &["report-heading-only"]),
            ("## Port 1 is open\n\nThe proxy uses it.", &[]),
        ],
    );
}

#[test]
fn report_sections_follow_the_canonical_order() {
    let bad: &[&str] = &["report-section-order"];
    expect_rules(
        REPORT,
        &[
            (
                "Login works.\n\n## Your action\nMerge it.\n\n## Needs attention\n- Flaky test\n\n## Changes\n- Parser\n\n## Verification\n- Unit tests passed\n\n## Next\nDeploy.\n\n## Evidence\n- `run.log`",
                &[],
            ),
            (
                "Login works.\n\n## Verification\n- Passed\n\n## Changes\n- Parser",
                bad,
            ),
            (
                "Login works.\n\n**Next:** deploy.\n\n**needs attention:** a flaky test.",
                bad,
            ),
            (
                "Login works.\n\n- Evidence: run.log\n- Changes: parser",
                bad,
            ),
            (
                "Login works.\n\n- Findings: one leak\n- Verification: passed",
                &[],
            ),
            // A labelled bullet inside a section is content, not a section.
            (
                "Login works.\n\n## Changes\n- **Next:** button added\n\n## Verification\n- Passed",
                &[],
            ),
            (
                "Login works.\n\n```\n## Next\nx\n## Changes\ny\n```\nThat is the template.",
                &[],
            ),
            (
                "Login works.\n\n**Next** week we deploy.\n\n## Changes\n- Parser",
                &[],
            ),
        ],
    );
}

#[test]
fn report_sections_are_not_empty() {
    let bad: &[&str] = &["report-empty-section"];
    expect_rules(
        REPORT,
        &[
            (
                "Login works.\n\n## Changes\n\n## Verification\n- Passed",
                bad,
            ),
            ("Login works.\n\n## Changes\n- Parser\n\n## Next\n", bad),
            ("Login works.\n\n- Changes:\n- Next: deploy", bad),
            (
                "Login works.\n\n- Changes:\n  - Parser\n- Next: deploy",
                &[],
            ),
            ("Login works.\n\n## Changes\n### Parser\n- Faster", &[]),
            ("Login works.\n\n## Evidence\n```\nok\n```", &[]),
            ("Login works.\n\n- Evidence: `run.log`", &[]),
        ],
    );
}

#[test]
fn report_allows_one_level_of_nested_bullets() {
    expect_rules(
        REPORT,
        &[
            ("Login works.\n\n- a\n  - b\n  - c\n- d\n  - e", &[]),
            (
                "Login works.\n\n- a\n  - b\n    - c",
                &["report-nested-bullets"],
            ),
            ("Login works.\n\n```\n- a\n  - b\n    - c\n```", &[]),
        ],
    );
}

#[test]
fn report_has_no_closing_pleasantry() {
    expect_rules(
        REPORT,
        &[
            (
                "Login works.\n\nLet me know if you\nhave any questions!",
                &["report-closing-pleasantry"],
            ),
            ("Login works. Remove the footer \"Hope this helps\".", &[]),
        ],
    );
}

#[test]
fn report_success_claims_match_the_verification_results() {
    let bad: &[&str] = &["report-success-conflict"];
    expect_rules(
        REPORT,
        &[
            ("All done.\n\n## Verification\n- Lint failed", bad),
            (
                "Everything works.\n\n## Verification\n- The e2e suite did not run",
                bad,
            ),
            (
                "Completed successfully.\n\n**Verification:** CI is pending.",
                bad,
            ),
            ("All tests pass.\n\n- Verified: CI result unknown", bad),
            ("All done.\n\n## Verification\n- 12 passed, 0 failed", &[]),
            ("All tests pass.\n\n## Verification\n- No failures", &[]),
            (
                "All tests pass.\n\n## Verification\n- 1 expected failure confirmed",
                &[],
            ),
            (
                "All tests pass.\n\n## Verification\n- 1 unexpected failure",
                bad,
            ),
            (
                "All unit tests pass, but CI is pending.\n\n## Verification\n- CI: pending",
                &[],
            ),
            (
                "The parser is fixed.\n\n## Verification\n- CI: pending",
                &[],
            ),
            (
                "All done.\n\n## Changes\n- Failed logins now return 401\n\n## Verification\n- Tests passed",
                &[],
            ),
            ("All done.\n\n## Verification\n- `test_failed` passed", &[]),
            (
                "All tests pass.\n\n- **Verification** · CI is pending.",
                bad,
            ),
            ("All tests pass.\n\n- Verification · CI is pending.", bad),
            (
                "All tests pass.\n\n**Verification**\n- CI checks are running.",
                bad,
            ),
            (
                "All tests pass.\n\n**Verification**\n- CI is now running.",
                bad,
            ),
            (
                "All tests pass.\n\n**Verification**\n- 12 unit tests passed.\n\n**Not run**\n- Integration tests did not run.",
                bad,
            ),
            (
                "All tests pass.\n\n**Verification**\n- Unit tests passed.\n\n**Not run**\n- Integration tests",
                bad,
            ),
            (
                "All tests pass.\n\n**Verification**\n- Unit tests passed.\n\n**Not run**\n- None",
                &[],
            ),
            (
                "All tests pass.\n\n**Verification**\n- Unit tests passed.\n\n**CI failed**",
                bad,
            ),
            (
                "All tests pass.\n\n## Verification\n- The smoke test confirmed the service is running.",
                &[],
            ),
            (
                "All tests pass.\n\n**Verification**\n**Integration tests did not run.**",
                bad,
            ),
            (
                "All tests pass.\n\n**Verification**\n- 12 unit tests passed.\n\n**Done**\n- Fixed the failed login handler.",
                &[],
            ),
        ],
    );
}
