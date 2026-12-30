use std::process::Command;

#[test]
fn parser_preserves_legacy_usage_status_and_errors() {
    for (args, usage, error) in [
        (
            "run-evals plan --trials xyz",
            include_str!("../../help/run-evals-plan.txt"),
            "run_evals.py plan: error: argument --trials: invalid int value: 'xyz'",
        ),
        (
            "run-evals run",
            include_str!("../../help/run-evals-run.txt"),
            "run_evals.py run: error: the following arguments are required: --runner, --condition, --output",
        ),
        (
            "run-evals validate --bad",
            include_str!("../../help/run-evals.txt"),
            "run_evals.py: error: unrecognized arguments: --bad",
        ),
        (
            "run-scenario-eval validate",
            include_str!("../../help/run-scenario-eval-validate.txt"),
            "run_scenario_eval.py validate: error: the following arguments are required: scenario",
        ),
        (
            "judge --runner fake",
            include_str!("../../help/judge.txt"),
            "judge.py: error: the following arguments are required: --responses, --output",
        ),
        (
            "check-adherence --format bad x",
            include_str!("../../help/check-adherence.txt"),
            "check_adherence.py: error: argument --format: invalid choice: 'bad' (choose from 'json', 'text')",
        ),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_marshal"))
            .args(args.split_whitespace())
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        assert_eq!(
            String::from_utf8(result.stderr).unwrap(),
            format!("{}\n{error}\n", usage.split_once("\n\n").unwrap().0),
            "{args}"
        );
    }
}
