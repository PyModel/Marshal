use super::{
    Selection,
    agent::{Budget, MAX_BUDGET, Runner, fingerprint},
    read_jsonl,
};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Args)]
pub(super) struct Options {
    #[command(flatten)]
    selection: Selection,
    #[arg(long,default_value_os_t=crate::root().join("evals/runners.example.json"))]
    runner_config: PathBuf,
    #[arg(long)]
    runner: String,
    #[arg(long,value_parser=super::CONDITIONS)]
    condition: String,
    #[arg(long)]
    condition_skill: Option<PathBuf>,
    #[arg(long, default_value_t = 2)]
    retries: u32,
    #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u64).range(1..=86_400))]
    timeout_seconds: u64,
    #[arg(long, allow_negative_numbers = true)]
    budget_usd: Option<f64>,
    #[arg(long)]
    allow_unmetered: bool,
    #[arg(long)]
    output: PathBuf,
}

fn skill_body(text: &str) -> String {
    let mut lines = text.lines();
    if lines.next().is_some_and(|s| s.trim() == "---") && lines.any(|s| s.trim() == "---") {
        return lines
            .collect::<Vec<_>>()
            .join("\n")
            .trim_start_matches('\n')
            .to_owned();
    }
    text.to_string()
}

pub(super) fn instructions(condition: &str, path: Option<&Path>) -> Result<String> {
    let skill = path
        .with_context(|| format!("--condition-skill is required for the {condition} condition"))?;
    Ok(skill_body(
        &fs::read_to_string(skill)
            .map_err(|err| super::file_error(skill, &err))?
            .replace("\r\n", "\n"),
    ))
}

pub(super) fn styled_prompt(task: &str, instructions: &str) -> String {
    format!(
        "Follow the response-style skill below while completing the task. Do not discuss or quote the skill.\n\n<response_style>\n{instructions}\n</response_style>\n\n<task>\n{task}\n</task>"
    )
}

fn prior_cost(row: &Value) -> Result<f64> {
    let cost = match &row["cost_usd"] {
        Value::Null | Value::Bool(false) => 0.0,
        Value::String(s) if s.is_empty() => 0.0,
        Value::String(s) => s.parse()?,
        cost => cost.as_f64().context("invalid cost_usd")?,
    };
    Ok(cost + row["failed_attempts_cost_usd"].as_f64().unwrap_or(0.0))
}

pub(super) fn generate(opts: Options) -> Result<i32> {
    let cases = opts.selection.load()?;
    let runner = Runner::load(&opts.runner_config, &opts.runner)?;
    let explicit = opts.budget_usd.is_some();
    if !runner.metered() {
        ensure!(
            opts.allow_unmetered,
            "The '{}' response format never reports dollar cost; rerun with --allow-unmetered only when the provider has a separate hard spending cap.",
            runner.format()
        );
        ensure!(
            !explicit,
            "--budget-usd cannot be enforced for an unmetered runner; remove it and rely on the provider's hard spending cap when using --allow-unmetered."
        );
    }
    let mut budget = Budget::new(opts.budget_usd.unwrap_or(MAX_BUDGET))?;
    budget.complete = runner.metered();
    let condition = &opts.condition;
    let mut prior = if opts.output.exists() {
        read_jsonl(&opts.output)?
    } else {
        vec![]
    };
    prior.retain(|row| row["condition"] == *condition && row["runner"] == opts.runner);
    for row in &prior {
        budget.spent += prior_cost(row)?;
        budget.complete &= !row["cost_usd"].is_null();
    }
    let skill = if condition == "baseline" {
        None
    } else {
        Some(instructions(condition, opts.condition_skill.as_deref())?)
    };
    if let Some(parent) = opts.output.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&opts.output)
        .map_err(|error| super::file_error(&opts.output, &error))?;
    let timeout = Duration::from_secs(opts.timeout_seconds);
    for trial in 1..=opts.selection.trials {
        for case in &cases {
            let id = case["id"].as_str().context("Case missing id")?;
            let task = case["prompt"].as_str().context("Case missing prompt")?;
            let prompt = skill
                .as_deref()
                .map_or_else(|| task.to_owned(), |skill| styled_prompt(task, skill));
            // The command names the model, and the prompt embeds the skill.
            let inputs = fingerprint(&json!([
                opts.runner,
                runner.command,
                runner.format(),
                runner.prompt_delivery,
                prompt
            ]));
            let earlier: Vec<_> = prior
                .iter()
                .filter(|row| row["case_id"] == id && row["trial"] == trial)
                .collect();
            if earlier.iter().any(|row| row["input_sha256"] == inputs) {
                println!("skip completed {condition} trial {trial}: {id}");
                continue;
            }
            if budget.exhausted() {
                eprintln!("Budget exhausted; stopping.");
                return Ok(2);
            }
            if !earlier.is_empty() {
                eprintln!(
                    "{condition} trial {trial}: {id}: {} already has a response from other inputs; the judge rejects duplicates, so use a separate --output for each skill or runner version",
                    opts.output.display()
                );
            }
            let ((), reply) = runner
                .request(
                    &prompt,
                    runner.prompt_delivery,
                    opts.retries,
                    timeout,
                    &mut budget,
                    |_| Ok(()),
                )
                .with_context(|| format!("{condition} trial {trial}: {id}"))?;
            if reply.cost.is_null() {
                ensure!(
                    opts.allow_unmetered,
                    "Runner did not report dollar cost; rerun with --allow-unmetered only when the provider has a separate hard spending cap."
                );
                ensure!(
                    !explicit,
                    "--budget-usd cannot be enforced because the runner did not report dollar cost; rerun without --budget-usd and rely on a provider hard spending cap."
                );
            }
            let mut row = json!({"case_id":id,"trial":trial,"condition":condition,"runner":opts.runner,"response":reply.text,"usage":reply.usage,"cost_usd":reply.cost,"input_sha256":inputs});
            if reply.wasted > 0.0 {
                row["failed_attempts_cost_usd"] = json!(reply.wasted);
            }
            writeln!(file, "{}", crate::json_line(&row))?;
            file.flush()?;
            println!("{condition} trial {trial}: {id}");
        }
    }
    if budget.complete {
        println!("Reported cost: ${:.4}", budget.spent);
    } else {
        println!("Reported cost: unavailable (runner did not report dollar cost)");
    }
    Ok(0)
}
