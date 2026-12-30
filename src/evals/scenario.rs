use super::{
    agent::{claude_failed, first_document},
    file_error, process, read_jsonl,
    runner::{instructions, styled_prompt},
    validate_cases,
};
use anyhow::{Result, bail, ensure};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const CALL_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Parser)]
#[command(
    name = "run_scenario_eval.py",
    about = "Capture a resumed Claude conversation for the existing judge/score workflow."
)]
struct Cli {
    #[command(subcommand)]
    action: Action,
}
#[derive(Subcommand)]
enum Action {
    Validate { scenario: PathBuf },
    Run(Capture),
}
#[derive(clap::Args)]
struct Capture {
    #[arg(long)]
    scenario: PathBuf,
    #[arg(long,value_parser=["baseline","candidate"])]
    condition: String,
    #[arg(long)]
    condition_skill: Option<PathBuf>,
    #[arg(long)]
    model: String,
    #[arg(long, default_value_t = 1, allow_negative_numbers = true)]
    trial: i64,
    #[arg(long, allow_negative_numbers = true)]
    budget_usd: f64,
    #[arg(long)]
    output: PathBuf,
}

pub fn load(path: &Path) -> Result<Value> {
    let mut cases = read_jsonl(&path.join("case.jsonl"))?;
    let errors = validate_cases(&cases);
    ensure!(
        cases.len() == 1 && errors.is_empty(),
        "Expected one valid scenario case: {}",
        errors.join("; ")
    );
    let case = cases.remove(0);
    let turns = case["turns"]
        .as_array()
        .filter(|a| a.len() >= 2)
        .ok_or_else(|| anyhow::anyhow!("Scenario needs at least two turns"))?;
    let mut seen = HashSet::new();
    for turn in turns {
        ensure!(
            super::nonempty(&turn["id"]) && super::nonempty(&turn["prompt"]),
            "Each turn needs a non-empty id and prompt"
        );
        ensure!(
            seen.insert(turn["id"].as_str()),
            "Duplicate turn id: {}",
            turn["id"].as_str().unwrap_or_default()
        );
    }
    Ok(case)
}

fn call(
    command: &mut Command,
    prompt: &str,
    spent: f64,
    timeout: Duration,
) -> Result<(String, f64)> {
    let captured = process::run(command, Some(prompt), timeout)
        .map_err(|err| file_error(Path::new("claude"), &err))?;
    let Some(status) = captured.status else {
        bail!("Claude timed out; call cost unavailable; reported so far: ${spent:.6}");
    };
    let read = |bytes| -> Result<String> {
        let text = String::from_utf8(bytes)?.replace("\r\n", "\n");
        Ok(text.trim().to_owned())
    };
    let out = read(captured.stdout)?;
    let error = read(captured.stderr)?;
    let payload = first_document(&out);
    let Some((message, cost)) = payload.as_ref().ok().and_then(|obj| {
        obj["total_cost_usd"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| (obj, v))
    }) else {
        let detail = if !error.is_empty() {
            error
        } else if let Err(err) = payload {
            err.to_string()
        } else {
            "invalid total_cost_usd".to_owned()
        };
        bail!(
            "Claude returned invalid JSON or cost ({detail}); call cost unavailable; reported so far: ${spent:.6}"
        );
    };
    let text = message["result"].as_str().unwrap_or_default();
    if !status.success() || claude_failed(message) || text.trim().is_empty() {
        let detail = if !error.is_empty() {
            error.as_str()
        } else if text.is_empty() {
            "missing response"
        } else {
            text
        };
        bail!(
            "Claude failed: {detail}; cumulative reported cost: ${:.6}",
            spent + cost
        );
    }
    Ok((text.trim().to_owned(), cost))
}

fn capture(args: Capture) -> Result<i32> {
    let case = load(&args.scenario)?;
    ensure!(
        args.budget_usd > 0.0 && args.budget_usd <= 25.0 && args.trial >= 1,
        "Budget must be in (0, 25]; trial must be positive"
    );
    let turns = case["turns"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("Scenario needs at least two turns"))?;
    let task = turns[0]["prompt"].as_str().unwrap_or_default();
    let first = if args.condition == "candidate" {
        let body = instructions(&args.condition, args.condition_skill.as_deref())?;
        ensure!(!body.trim().is_empty(), "Candidate skill cannot be empty");
        styled_prompt(task, &body)
    } else {
        task.to_owned()
    };
    let session = uuid::Uuid::new_v4().to_string();
    if let Some(parent) = args.output.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut destination =
        fs::File::create_new(&args.output).map_err(|err| file_error(&args.output, &err))?;
    let cwd = tempfile::Builder::new()
        .prefix("scenario-eval-")
        .tempdir()?;
    let mut spent = 0.0;
    let mut transcript = Vec::with_capacity(turns.len());
    for (index, turn) in turns.iter().enumerate() {
        // Truncate to provider precision to avoid granting more than the remaining cap.
        let remaining = ((args.budget_usd - spent) * 1e6_f64).floor() / 1e6;
        ensure!(
            remaining > 0.0,
            "Budget exhausted; reported cost: ${spent:.6}"
        );
        let prompt = if index == 0 {
            &first
        } else {
            turn["prompt"].as_str().unwrap_or_default()
        };
        let mut cmd = Command::new("claude");
        cmd.current_dir(cwd.path()).args([
            "--safe-mode",
            "--strict-mcp-config",
            "--print",
            "--output-format",
            "json",
            "--model",
            &args.model,
            "--tools",
            "",
            if index == 0 {
                "--session-id"
            } else {
                "--resume"
            },
            &session,
            "--max-budget-usd",
            &format!("{remaining:.6}"),
        ]);
        // Standard input keeps a prompt such as `--version` from being read as a flag.
        let (response, cost) = call(&mut cmd, prompt, spent, CALL_TIMEOUT)?;
        spent += cost;
        ensure!(
            spent <= args.budget_usd,
            "Budget exceeded; reported cost: ${spent:.6}"
        );
        transcript.push(json!({"turn_id":turn["id"],"prompt":turn["prompt"],"response":response}));
    }
    let row = json!({"case_id":case["id"],"trial":args.trial,"condition":args.condition,"runner":format!("claude:{}",args.model),"session_id":session,"response":crate::json_line(&Value::Array(transcript)),"cost_usd":spent});
    writeln!(destination, "{}", crate::json_line(&row))?;
    println!(
        "Conversation saved to {}; reported cost: ${spent:.6}. Not graded.",
        args.output.display()
    );
    Ok(0)
}

pub fn run(args: &[String]) -> Result<i32> {
    let cli: Cli = match crate::help::parse("run-scenario-eval", args) {
        Ok(value) => value,
        Err(code) => return Ok(code),
    };
    let result = match cli.action {
        Action::Validate { scenario } => load(&scenario).map(|_| {
            println!(
                "Valid scenario: {}",
                scenario.file_name().unwrap_or_default().to_string_lossy()
            );
            0
        }),
        Action::Run(options) => capture(options),
    };
    result.map_err(|err| anyhow::anyhow!("error: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_child_times_out() {
        let err = call(
            Command::new("sleep").arg("5"),
            "",
            0.1,
            Duration::from_millis(50),
        )
        .expect_err("provider must be stopped");
        assert_eq!(
            err.to_string(),
            "Claude timed out; call cost unavailable; reported so far: $0.100000"
        );
    }
}
