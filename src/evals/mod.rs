//! Paired evaluation commands and the shared case catalog.
pub(crate) mod agent;
pub(crate) mod process;
mod runner;
pub mod scenario;
pub(crate) mod summary;

use anyhow::{Result, ensure};
use clap::{Args, Parser, Subcommand};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub(crate) const CONDITIONS: [&str; 3] = ["baseline", "candidate", "comparator"];

pub(crate) fn neutral_cwd() -> Result<tempfile::TempDir> {
    Ok(tempfile::Builder::new()
        .prefix("eval-neutral-cwd-")
        .tempdir()?)
}

pub(crate) fn read_jsonl(path: &Path) -> Result<Vec<Value>> {
    let text = fs::read_to_string(path).map_err(|err| file_error(path, &err))?;
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: Value = serde_json::from_str(line).map_err(|err| {
            anyhow::anyhow!(
                "{}: line {}: {}",
                path.display(),
                index + 1,
                json_error(&err)
            )
        })?;
        ensure!(
            row.is_object(),
            "{}: line {}: expected a JSON object",
            path.display(),
            index + 1
        );
        rows.push(row);
    }
    Ok(rows)
}
pub(crate) fn file_error(path: &Path, error: &std::io::Error) -> anyhow::Error {
    let msg = error.to_string();
    if let Some(code) = error.raw_os_error() {
        let detail = msg.split(" (os error").next().unwrap_or(&msg);
        anyhow::anyhow!("[Errno {code}] {detail}: '{}'", path.display())
    } else {
        anyhow::anyhow!("{}: {error}", path.display())
    }
}
fn json_error(error: &serde_json::Error) -> String {
    let msg = error.to_string();
    match msg.split(" at line ").next() {
        Some("expected value" | "expected ident" | "EOF while parsing a value") => {
            "Expecting value".into()
        }
        Some("key must be a string" | "EOF while parsing an object") => {
            "Expecting property name enclosed in double quotes".into()
        }
        Some("expected `:`") => "Expecting ':' delimiter".into(),
        Some("trailing characters") => "Extra data".into(),
        Some(s) => s.into(),
        None => msg,
    }
}
fn nonempty(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty())
}

pub fn validate_cases(cases: &[Value]) -> Vec<String> {
    static LANG: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^[a-z]{2,3}(?:-[A-Za-z0-9]{2,8})*$")
            .expect("literal language pattern is valid")
    });
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    let mut controls = Vec::new();
    for (number, case) in (1..).zip(cases) {
        let missing: Vec<_> = ["category", "criteria", "id", "prompt", "risk"]
            .into_iter()
            .filter(|f| case.get(f).is_none())
            .collect();
        if !missing.is_empty() {
            errors.push(format!(
                "Case {number}: missing fields: {}",
                missing.join(", ")
            ));
            continue;
        }
        let Some(id) = case["id"].as_str().filter(|s| !s.trim().is_empty()) else {
            errors.push(format!("Case {number}: id must be a non-empty string"));
            continue;
        };
        if !seen.insert(id) {
            errors.push(format!("Duplicate case id: {id}"));
        }
        for field in ["category", "prompt"] {
            if !nonempty(&case[field]) {
                errors.push(format!("Case {id}: {field} must be a non-empty string"));
            }
        }
        if !matches!(case["risk"].as_str(), Some("low" | "medium" | "high")) {
            errors.push(format!("Case {id}: risk must be low, medium, or high"));
        }
        if !case["criteria"]
            .as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(nonempty))
        {
            errors.push(format!(
                "Case {id}: criteria must be a non-empty list of strings"
            ));
        }
        let lang = case["language"].as_str().filter(|s| LANG.is_match(s));
        if case.get("language").is_some() && lang.is_none() {
            errors.push(format!(
                "Case {id}: language must be a valid BCP 47 tag (e.g. en, fa, ar)"
            ));
        }
        let direction = case["direction"]
            .as_str()
            .filter(|s| matches!(*s, "ltr" | "rtl"));
        if case.get("direction").is_some() && direction.is_none() {
            errors.push(format!("Case {id}: direction must be ltr or rtl"));
        }
        if let (Some(language), Some(dir)) = (lang, direction) {
            let required = match language.split('-').next() {
                Some("ar" | "fa" | "he" | "ur") => "rtl",
                Some("en") => "ltr",
                _ => dir,
            };
            if dir != required {
                errors.push(format!(
                    "Case {id}: language '{language}' must use direction '{required}'"
                ));
            }
        }
        if case.get("rule").is_some_and(|v| !nonempty(v)) {
            errors.push(format!("Case {id}: rule must be a non-empty string"));
        }
        if let Some(value) = case.get("control_id") {
            match value.as_str() {
                Some(s) if s == id => {
                    errors.push(format!("Case {id}: control_id cannot reference itself"))
                }
                Some(s) if !s.trim().is_empty() => controls.push((id, s)),
                _ => errors.push(format!("Case {id}: control_id must be a non-empty string")),
            }
        }
    }
    for (id, ref_id) in controls {
        if !seen.contains(ref_id) {
            errors.push(format!(
                "Case {id}: control_id '{ref_id}' does not match any case id"
            ));
        }
    }
    errors
}

fn default_cases() -> PathBuf {
    crate::root().join("evals/cases.jsonl")
}

#[derive(Args)]
struct Selection {
    #[arg(long,default_value_os_t=default_cases())]
    cases: PathBuf,
    #[arg(long)]
    case: Vec<String>,
    #[arg(long)]
    language: Vec<String>,
    #[arg(long,value_parser=["ltr","rtl"])]
    direction: Option<String>,
    #[arg(long, default_value_t = 3, allow_negative_numbers = true)]
    trials: i64,
}
impl Selection {
    fn load(&self) -> Result<Vec<Value>> {
        let cases = read_jsonl(&self.cases)?;
        let errors = validate_cases(&cases);
        ensure!(errors.is_empty(), "{}", errors.join("\n"));
        filter_cases(cases, &self.case, &self.language, self.direction.as_deref())
    }
}

pub fn filter_cases(
    mut cases: Vec<Value>,
    case_ids: &[String],
    language: &[String],
    direction: Option<&str>,
) -> Result<Vec<Value>> {
    if case_ids.is_empty() && language.is_empty() && direction.is_none_or(str::is_empty) {
        return Ok(cases);
    }
    let ids: BTreeSet<_> = case_ids.iter().map(String::as_str).collect();
    let languages: BTreeSet<_> = language.iter().map(|s| s.trim().to_lowercase()).collect();
    let mut unknown = ids.clone();
    let mut unknown_languages = languages.clone();
    for row in &cases {
        if let Some(id) = row["id"].as_str() {
            unknown.remove(id);
        }
        if let Some(lang) = row["language"].as_str() {
            unknown_languages.remove(&lang.to_lowercase());
        }
    }
    ensure!(
        unknown.is_empty(),
        "--case matched no evaluation case: {}",
        unknown.into_iter().collect::<Vec<_>>().join(", ")
    );
    ensure!(
        unknown_languages.is_empty(),
        "--language matched no evaluation case: {}",
        unknown_languages.into_iter().collect::<Vec<_>>().join(", ")
    );
    if let Some(d) = direction {
        ensure!(
            matches!(d, "ltr" | "rtl"),
            "--direction must be ltr or rtl, got '{d}'"
        );
    }
    cases.retain(|row| {
        (ids.is_empty() || row["id"].as_str().is_some_and(|s| ids.contains(s)))
            && (languages.is_empty()
                || row["language"]
                    .as_str()
                    .is_some_and(|s| languages.contains(&s.to_lowercase())))
            && direction.as_ref().is_none_or(|d| row["direction"] == *d)
    });
    ensure!(!cases.is_empty(), "Filters matched no evaluation cases");
    Ok(cases)
}

#[derive(Parser)]
#[command(
    name = "run_evals.py",
    about = "Validate, run, and score paired response-quality evaluations."
)]
struct Cli {
    #[command(subcommand)]
    action: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Validate the case catalog
    Validate {
        #[arg(long,default_value_os_t=default_cases())]
        cases: PathBuf,
    },
    /// Print the paired run matrix as JSONL
    Plan {
        #[command(flatten)]
        selection: Selection,
        #[arg(long)]
        include_comparator: bool,
    },
    /// Aggregate manually judged score rows
    Score {
        scores: PathBuf,
        #[arg(long,default_value_os_t=default_cases())]
        cases: PathBuf,
    },
    /// Pair scores and report per-case deltas and per-dimension statistics
    Compare { scores: PathBuf },
    /// Aggregate token and cost usage from recorded responses
    Measure { responses: PathBuf },
    /// Run one evaluation condition
    Run(runner::Options),
}

pub fn run(args: &[String]) -> Result<i32> {
    let cli: Cli = match crate::help::parse("run-evals", args) {
        Ok(value) => value,
        Err(code) => return Ok(code),
    };
    match cli.action {
        Action::Validate { cases } => {
            let errors = validate_cases(&read_jsonl(&cases)?);
            if !errors.is_empty() {
                for msg in errors {
                    eprintln!("ERROR: {msg}");
                }
                return Ok(1);
            }
            println!("Evaluation cases are valid.");
        }
        Action::Plan {
            selection,
            include_comparator,
        } => {
            let cases = selection.load()?;
            let conditions = &CONDITIONS[..if include_comparator { 3 } else { 2 }];
            for trial in 1..=selection.trials {
                for case in &cases {
                    for condition in conditions {
                        let mut row =
                            json!({"case_id":case["id"],"trial":trial,"condition":condition});
                        for field in ["language", "direction", "rule", "control_id"] {
                            if let Some(value) = case.get(field) {
                                row[field] = value.clone();
                            }
                        }
                        println!("{}", crate::json_line(&row));
                    }
                }
            }
        }
        Action::Run(options) => return runner::generate(options),
        Action::Compare { scores } => println!("{:#}", summary::compare(&read_jsonl(&scores)?)?),
        Action::Score { scores, cases } => println!(
            "{:#}",
            summary::score(&read_jsonl(&scores)?, &read_jsonl(&cases)?)?
        ),
        Action::Measure { responses } => {
            println!("{:#}", summary::measure(&read_jsonl(&responses)?)?)
        }
    }
    Ok(0)
}
