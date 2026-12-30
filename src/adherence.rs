use crate::evals;
use anyhow::{Result, ensure};
use clap::Parser;
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::LazyLock};

mod adhd;
mod standard;
mod text;

/// Rule identifier and category.
type Rule = (&'static str, &'static str);

#[derive(Clone, Copy)]
enum Standard {
    Adhd,
    Report,
}

impl Standard {
    fn rules(self) -> &'static [Rule] {
        match self {
            Self::Adhd => adhd::RULES,
            Self::Report => standard::RULES,
        }
    }

    fn check(self, response: &str, long: bool) -> Vec<Value> {
        let mut findings = match self {
            Self::Adhd => adhd::check(response, long),
            Self::Report => standard::check(response),
        };
        findings.sort_by_cached_key(|v| {
            (
                v["line"].as_u64(),
                self.rules().iter().position(|&(id, _)| v["rule"] == id),
                v["match"].as_str().map(str::to_owned),
            )
        });
        findings
    }

    fn zero_counts(self) -> Value {
        self.rules()
            .iter()
            .map(|&(id, _)| (id.to_owned(), json!(0)))
            .collect()
    }
}

fn finding((rule, category): Rule, value: &str, line: usize) -> Value {
    json!({"rule":rule,"category":category,"match":value,"line":line})
}

/// Whether a prompt turns ADHD mode on or off, by the phrases that the plugin accepts.
fn mode_switch(prompt: &str) -> Option<bool> {
    static STOP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"^["'`“”‘’]*(?:(?:stop adhd mode|normal mode)["'`“”‘’.!]*$|stop adhd mode(?:[.,;:!]|\s+(?:and|then)\b|\s*\n))"#,
        )
        .expect("stop phrase")
    });
    static COMMAND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[/$](?:skill:|marshal:)?marshal(?:\s+(?P<mode>on|off|stop))?[.!]*$")
            .expect("mode command")
    });
    let prompt = prompt.trim().to_lowercase();
    if STOP.is_match(&prompt) {
        return Some(false);
    }
    COMMAND
        .captures(&prompt)
        .map(|found| !matches!(found.name("mode").map(|m| m.as_str()), Some("off" | "stop")))
}

fn inspect(standard: Standard, response: &str, long: bool) -> Value {
    let transcript = serde_json::from_str::<Vec<Value>>(response)
        .ok()
        .filter(|items| {
            !items.is_empty()
                && items.iter().all(|item| {
                    item["response"].is_string()
                        && (item.get("prompt").is_some() || item.get("turn_id").is_some())
                })
        });
    let mut result = json!({"clean":true,"turns_checked":1,"post_stop_turns":0,"violations":[]});
    let Some(items) = transcript else {
        let found = standard.check(response, long);
        result["clean"] = json!(found.is_empty());
        result["violations"] = Value::Array(found);
        return result;
    };
    let mut active = true;
    let mut checked = 0;
    let mut violations = Vec::new();
    let mut turns = Vec::new();
    for (i, item) in items.iter().enumerate() {
        // The reporting standard is permanent: only ADHD mode has an off switch.
        if matches!(standard, Standard::Adhd)
            && let Some(on) = item["prompt"].as_str().and_then(mode_switch)
        {
            active = on;
        }
        let id = item["turn_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map_or_else(|| format!("turn-{}", i + 1), str::to_owned);
        let found = standard.check(item["response"].as_str().expect("validated turn"), long);
        if active {
            checked += 1;
            for mut v in found.iter().cloned() {
                v["turn_id"] = json!(id);
                violations.push(v);
            }
        }
        turns.push(json!({"turn_id":id,"active":active,"violations":found}));
    }
    json!({"clean":violations.is_empty(),"turns_checked":checked,"post_stop_turns":items.len()-checked,"violations":violations,"turns":turns})
}

fn summarize(standard: Standard, rows: Vec<Value>, cases: &Value) -> Result<Value> {
    ensure!(!rows.is_empty(), "No response rows to check");
    let mut groups = BTreeMap::new();
    for (n, row) in (1..).zip(&rows) {
        for field in ["case_id", "condition"] {
            ensure!(
                row[field].as_str().is_some_and(|s| !s.trim().is_empty()),
                "Response {n}: {field} must be a non-empty string"
            );
        }
        let condition = row["condition"].as_str().expect("validated condition");
        ensure!(
            evals::CONDITIONS.contains(&condition),
            "Response {n}: unsupported condition '{condition}'"
        );
        ensure!(
            row["trial"].as_u64().is_some_and(|t| t > 0),
            "Response {n}: trial must be a positive integer"
        );
        ensure!(
            row["response"].is_string(),
            "Response {n}: response must be a string"
        );
        groups.entry(condition).or_insert_with(Vec::new).push(row);
    }
    let rules: Vec<_> = standard.rules().iter().map(|&(id, _)| id).collect();
    let mut summary = json!({"rules":rules,"conditions":{},"delta":{},"cases":[]});
    let mut records = Vec::new();
    for (name, group) in groups {
        let mut counts = standard.zero_counts();
        let mut clean = 0i64;
        let mut checked = 0;
        let mut stopped = 0;
        for row in &group {
            let case = row["case_id"].as_str().expect("validated case");
            let long = matches!(
                cases[case]["category"].as_str(),
                Some("explanation" | "user-preference")
            );
            let result = inspect(
                standard,
                row["response"].as_str().expect("validated response"),
                long,
            );
            checked += number(&result["turns_checked"]);
            stopped += number(&result["post_stop_turns"]);
            clean += i64::from(result["clean"] == true);
            for v in result["violations"].as_array().expect("findings array") {
                let rule = v["rule"].as_str().expect("finding has rule");
                counts[rule] = json!(number(&counts[rule]) + 1);
            }
            let mut record = json!({"case_id":case,"trial":row["trial"],"condition":name});
            record
                .as_object_mut()
                .expect("record object")
                .extend(result.as_object().expect("inspection object").clone());
            records.push(record);
        }
        let total: i64 = rules.iter().map(|r| number(&counts[*r])).sum();
        summary["conditions"][name] = json!({"rows":group.len(),"turns_checked":checked,"post_stop_turns":stopped,"clean_rows":clean,"clean_rate":clean as f64/group.len() as f64,"total_violations":total,"violations_by_rule":counts});
    }
    summary["cases"] = Value::Array(records);
    let conditions = &summary["conditions"];
    let base = &conditions["baseline"];
    let mut delta = json!({});
    if !base.is_null() {
        for (name, stats) in conditions.as_object().expect("conditions object") {
            if name == "baseline" {
                continue;
            }
            let mut counts = standard.zero_counts();
            for &rule in &rules {
                counts[rule] = json!(
                    number(&stats["violations_by_rule"][rule])
                        - number(&base["violations_by_rule"][rule])
                );
            }
            delta[name] = json!({"clean_rows":number(&stats["clean_rows"])-number(&base["clean_rows"]),"clean_rate":rate(stats)-rate(base),"total_violations":number(&stats["total_violations"])-number(&base["total_violations"]),"violations_by_rule":counts});
        }
    }
    summary["delta"] = delta;
    Ok(summary)
}

fn number(v: &Value) -> i64 {
    v.as_i64().expect("integral report count")
}
fn rate(v: &Value) -> f64 {
    v["clean_rate"].as_f64().expect("numeric rate")
}

fn report(summary: &Value) -> String {
    let conditions = summary["conditions"].as_object().expect("condition map");
    let deltas = summary["delta"].as_object().expect("difference map");
    let mut lines = vec![
        "Condition summary".to_owned(),
        format!(
            "{:<14} {:>5} {:>6} {:>6} {:>7} {:>10}",
            "Condition", "Rows", "Turns", "Clean", "Rate", "Violations"
        ),
        "-".repeat(53),
    ];
    for (name, s) in conditions {
        let percent = format!("{:.1}%", rate(s) * 100.);
        lines.push(format!(
            "{name:<14} {:>5} {:>6} {:>6} {percent:>7} {:>10}",
            number(&s["rows"]),
            number(&s["turns_checked"]),
            number(&s["clean_rows"]),
            number(&s["total_violations"])
        ));
    }
    if !deltas.is_empty() {
        lines.push("\nDelta vs baseline (condition - baseline)".into());
        for (name, d) in deltas {
            lines.push(format!(
                "  {name}: clean_rate {:+.1}pp, clean_rows {:+}, total_violations {:+}",
                rate(d) * 100.,
                number(&d["clean_rows"]),
                number(&d["total_violations"])
            ));
        }
    }
    lines.push("\nViolations by rule".into());
    let mut header = format!("{:<28}", "Rule");
    for name in conditions.keys() {
        header.push_str(&format!(" {name:>10}"));
    }
    if deltas.contains_key("candidate") {
        header.push_str("    Delta");
    }
    let bar = "-".repeat(header.len());
    lines.extend([header, bar]);
    for rule in summary["rules"].as_array().expect("rule list") {
        let rule = rule.as_str().expect("rule identifier");
        let mut row = format!("{rule:<28}");
        for stats in conditions.values() {
            row.push_str(&format!(
                " {:>10}",
                number(&stats["violations_by_rule"][rule])
            ));
        }
        if let Some(d) = deltas.get("candidate") {
            row.push_str(&format!(" {:+8}", number(&d["violations_by_rule"][rule])));
        }
        lines.push(row);
    }
    let mut heading = true;
    for case in summary["cases"].as_array().expect("case list") {
        for item in case["violations"].as_array().expect("violations list") {
            if heading {
                lines.push("\nFindings".into());
                heading = false;
            }
            let turn = item["turn_id"]
                .as_str()
                .map_or(String::new(), |id| format!("/{id}"));
            lines.push(format!(
                "  {} {}/trial {}{turn} line {}: {} ({})",
                case["condition"].as_str().expect("condition"),
                case["case_id"].as_str().expect("case"),
                case["trial"],
                item["line"],
                item["rule"].as_str().expect("rule"),
                item["match"].as_str().expect("match")
            ));
        }
    }
    lines.join("\n")
}

#[derive(Parser)]
#[command(name = "check_adherence.py")]
struct Args {
    responses: PathBuf,
    #[arg(long)]
    cases: Option<PathBuf>,
    #[arg(long,default_value="json",value_parser=["json","text"])]
    format: String,
    #[arg(long,default_value="adhd",value_parser=["adhd","report"])]
    standard: String,
    #[arg(long)]
    strict: bool,
}

fn load(args: &Args) -> Result<Value> {
    let rows = evals::read_jsonl(&args.responses)?;
    let mut cases = json!({});
    if let Some(path) = &args.cases {
        let loaded = evals::read_jsonl(path)?;
        let errors = evals::validate_cases(&loaded);
        ensure!(errors.is_empty(), "{}", errors.join("\n"));
        for case in loaded {
            let id = case["id"].as_str().expect("validated case id").to_owned();
            cases[id] = case;
        }
    }
    let standard = match args.standard.as_str() {
        "report" => Standard::Report,
        _ => Standard::Adhd,
    };
    summarize(standard, rows, &cases)
}

pub fn run(args: &[String]) -> Result<i32> {
    let opts: Args = match crate::help::parse("check-adherence", args) {
        Ok(value) => value,
        Err(code) => return Ok(code),
    };
    let summary = match load(&opts) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: {e}");
            return Ok(1);
        }
    };
    if opts.format == "text" {
        println!("{}", report(&summary));
    } else {
        println!("{}", serde_json::to_string_pretty(&summary)?);
    }
    let groups = summary["conditions"].as_object().expect("summary groups");
    let strict_group = groups
        .get("candidate")
        .or_else(|| groups.values().next().filter(|_| groups.len() == 1));
    Ok(i32::from(
        opts.strict && strict_group.is_some_and(|g| number(&g["total_violations"]) > 0),
    ))
}
