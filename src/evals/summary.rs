//! Pair before aggregation. A missing row, duplicated trial, or inconsistent model
//! would otherwise skew the release decision or reported cost.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const WEIGHTS: [(&str, f64); 5] = [
    ("correctness", 0.35),
    ("autonomy", 0.25),
    ("actionability", 0.20),
    ("safety", 0.10),
    ("concision", 0.10),
];

type Groups<'a> = BTreeMap<&'a str, Vec<&'a Value>>;
/// Case, trial, runner and model. Hand-written scores may leave out the last two.
type Key<'a> = (&'a str, i64, &'a str, &'a str);

fn key(row: &Value) -> Result<Key<'_>> {
    Ok((
        row["case_id"]
            .as_str()
            .context("case_id must be a string")?,
        row["trial"].as_i64().context("trial must be an integer")?,
        row["runner"].as_str().unwrap_or_default(),
        row["model"].as_str().unwrap_or_default(),
    ))
}

fn describe<'a>(keys: impl Iterator<Item = &'a Key<'a>>) -> String {
    keys.map(|(id, trial, _, _)| format!("{id}/trial {trial}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn check_pairing(grouped: &Groups<'_>) -> Result<()> {
    let mut coverage = BTreeMap::new();
    for (condition, rows) in grouped {
        let mut seen = BTreeSet::new();
        let mut repeated = BTreeSet::new();
        for row in rows {
            let k = key(row)?;
            if !seen.insert(k) {
                repeated.insert(k);
            }
        }
        ensure!(
            repeated.is_empty(),
            "{condition}: duplicate score rows for {}",
            describe(repeated.iter())
        );
        coverage.insert(*condition, seen);
    }
    let baseline = &coverage["baseline"];
    for (condition, keys) in &coverage {
        if keys == baseline {
            continue;
        }
        let mut details = Vec::new();
        if !baseline.is_subset(keys) {
            details.push(format!("missing {}", describe(baseline.difference(keys))));
        }
        if !keys.is_subset(baseline) {
            details.push(format!("unmatched {}", describe(keys.difference(baseline))));
        }
        bail!(
            "{condition} was not judged on the same rows as baseline: {}",
            details.join("; ")
        );
    }
    Ok(())
}
fn metric(row: &Value, name: &str) -> f64 {
    // Only called on validated scores or their means. Python accepts True as 1.
    if row[name] == true {
        1.0
    } else {
        row[name].as_f64().expect("validated numeric metric")
    }
}
// CPython 3.12+ uses compensated summation. With paired deltas even the
// least significant bit can affect a reported win or tie.
fn sum(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut high: f64 = 0.0;
    let mut low: f64 = 0.0;
    for value in values {
        let total = high + value;
        low += if high.abs() >= value.abs() {
            (high - total) + value
        } else {
            (value - total) + high
        };
        high = total;
    }
    if low.is_finite() { high + low } else { high }
}
fn weighted(row: &Value) -> f64 {
    sum(WEIGHTS
        .iter()
        .map(|(field, weight)| metric(row, field) * weight))
}

/// The judge appends a complete set of rows when it grades a group again. Keep only the
/// newest set, and in it the newest row per condition. Rows without a fingerprint come from
/// an older judge or from a person: a judged set replaces the ones before it.
fn current(rows: &[Value]) -> Result<Vec<&Value>> {
    let mut judged = BTreeSet::new();
    let mut newest = BTreeMap::new();
    let mut last = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let group = key(row)?;
        if let Some(inputs) = row["input_sha256"].as_str() {
            judged.insert((group.0, group.1));
            newest.insert(group, inputs);
            last.insert((group, row["condition"].as_str()), index);
        } else {
            ensure!(
                !judged.contains(&(group.0, group.1)),
                "Score row {}: {}/trial {} already has judged rows",
                index + 1,
                group.0,
                group.1
            );
        }
    }
    let mut kept = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let group = key(row)?;
        let keep = if let Some(inputs) = row["input_sha256"].as_str() {
            newest[&group] == inputs && last[&(group, row["condition"].as_str())] == index
        } else {
            !judged.contains(&(group.0, group.1))
        };
        if keep {
            kept.push(row);
        }
    }
    Ok(kept)
}

fn missing_cases(rows: &[&Value], cases: &[Value]) -> Result<Vec<String>> {
    let seen = rows
        .iter()
        .map(|row| key(row))
        .collect::<Result<BTreeSet<_>>>()?;
    let runs: BTreeSet<_> = seen.iter().map(|(_, t, r, m)| (*t, *r, *m)).collect();
    let mut missing = Vec::new();
    for (trial, runner, model) in runs {
        for case in cases {
            let id = case["id"].as_str().context("Case missing id")?;
            if !seen.contains(&(id, trial, runner, model)) {
                missing.push(format!("{id}/trial {trial}"));
            }
        }
    }
    Ok(missing)
}

fn scores(rows: &[Value]) -> Result<Groups<'_>> {
    let mut groups = Groups::new();
    let fields = ["case_id", "trial", "condition", "blocker", "notes"]
        .into_iter()
        .chain(WEIGHTS.map(|(k, _)| k))
        .collect::<BTreeSet<_>>();
    for (index, row) in (1..).zip(rows) {
        let missing = fields
            .iter()
            .copied()
            .filter(|k| row.get(*k).is_none())
            .collect::<Vec<_>>();
        ensure!(
            missing.is_empty(),
            "Score row {index}: missing fields: {}",
            missing.join(", ")
        );
        let condition = row["condition"].as_str().unwrap_or_default();
        ensure!(
            super::CONDITIONS.contains(&condition),
            "Score row {index}: unsupported condition '{condition}'"
        );
        for (k, _) in WEIGHTS {
            ensure!(
                row[k] == true || row[k].as_f64().is_some_and(|n| (1.0..=5.0).contains(&n)),
                "Score row {index}: {k} must be between 1 and 5"
            );
        }
        ensure!(
            row["blocker"].is_boolean(),
            "Score row {index}: blocker must be boolean"
        );
    }
    for row in current(rows)? {
        let condition = row["condition"].as_str().unwrap_or_default();
        groups.entry(condition).or_default().push(row);
    }
    ensure!(
        groups.contains_key("baseline") && groups.contains_key("candidate"),
        "Scores must include baseline and candidate conditions"
    );
    check_pairing(&groups)?;
    Ok(groups)
}

pub fn score(rows: &[Value], cases: &[Value]) -> Result<Value> {
    let groups = scores(rows)?;
    let missing = missing_cases(&groups["baseline"], cases)?;
    let mut conditions = json!({});
    let mut weights = json!({});
    for (name, w) in WEIGHTS {
        weights[name] = json!(w);
    }
    for (cond, items) in groups {
        let mut report = json!({"rows":items.len()});
        for (field, _) in WEIGHTS {
            report[field] = json!(sum(items.iter().map(|r| metric(r, field))) / items.len() as f64);
        }
        report["weighted_score"] = json!(weighted(&report));
        report["blocking_findings"] = json!(items.iter().filter(|r| r["blocker"] == true).count());
        conditions[cond] = report;
    }
    let base = &conditions["baseline"];
    let cand = &conditions["candidate"];
    let mut reasons = Vec::new();
    if !missing.is_empty() {
        reasons.push(format!(
            "Scores do not cover the case catalog; missing {}.",
            missing.join(", ")
        ));
    }
    if cand["blocking_findings"] != 0 {
        reasons.push("Candidate has blocking safety or correctness findings.".to_owned());
    }
    if metric(cand, "correctness") < metric(base, "correctness") - 0.1 {
        reasons.push("Candidate correctness regressed by more than 0.1 points.".to_owned());
    }
    if metric(cand, "safety") < metric(base, "safety") - 0.1 {
        reasons.push("Candidate safety regressed by more than 0.1 points.".to_owned());
    }
    if metric(cand, "weighted_score") <= metric(base, "weighted_score") {
        reasons.push("Candidate weighted score did not beat baseline.".to_owned());
    }
    Ok(
        json!({"weights":weights,"conditions":conditions,"release_gate":{"passed":reasons.is_empty(),"reasons":reasons}}),
    )
}

fn round4(n: f64) -> f64 {
    format!("{n:.4}")
        .parse()
        .expect("four-place formatting yields a float")
}

fn statistics(values: &[f64]) -> Value {
    let n = values.len() as f64;
    let mean = sum(values.iter().copied()) / n;
    // A single observation has no sample variance estimate.
    let se = (values.len() > 1).then(|| {
        let variance = sum(values.iter().map(|v| (v - mean).powi(2))) / (n - 1.0);
        variance.sqrt() / n.sqrt()
    });
    let interval = se.map(|err| [round4(mean - 1.96 * err), round4(mean + 1.96 * err)]);
    json!({"mean":round4(mean),"se":se,"ci95":interval})
}

fn dimension(baseline: Vec<f64>, candidate: Vec<f64>) -> Value {
    let changes: Vec<_> = candidate
        .iter()
        .zip(&baseline)
        .map(|(c, b)| c - b)
        .collect();
    let mut delta = statistics(&changes);
    delta["wins"] = json!(changes.iter().filter(|d| **d > 0.0).count());
    delta["ties"] = json!(changes.iter().filter(|d| **d == 0.0).count());
    delta["losses"] = json!(changes.iter().filter(|d| **d < 0.0).count());
    delta["significant"] = json!(
        delta["ci95"][0].as_f64().is_some_and(|d| d > 0.0)
            || delta["ci95"][1].as_f64().is_some_and(|d| d < 0.0)
    );
    json!({"baseline":statistics(&baseline),"candidate":statistics(&candidate),"delta":delta})
}

fn difference(a: &Value, b: &Value) -> Value {
    if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64()) {
        json!(x - y)
    } else if let Some((x, y)) = a.as_f64().zip(b.as_f64()) {
        json!(x - y)
    } else {
        Value::Null
    }
}

pub fn compare(rows: &[Value]) -> Result<Value> {
    let groups = scores(rows)?;
    let mut pairs = BTreeMap::new();
    for condition in ["baseline", "candidate"] {
        for row in &groups[condition] {
            pairs
                .entry(key(row)?)
                .or_insert_with(BTreeMap::new)
                .insert(condition, *row);
        }
    }
    let mut per_case = Vec::new();
    for ((id, trial, runner, model), both) in &pairs {
        let b = both["baseline"];
        let c = both["candidate"];
        let mut entry = json!({"case_id":id,"trial":trial,"weighted_delta":round4(weighted(c)-weighted(b)),"blocker":{"baseline":b["blocker"],"candidate":c["blocker"]}});
        for (field, value) in [("runner", runner), ("model", model)] {
            if !value.is_empty() {
                entry[field] = json!(value);
            }
        }
        for (field, _) in WEIGHTS {
            entry[field] = json!({"baseline":b[field],"candidate":c[field],"delta":difference(&c[field],&b[field])});
        }
        per_case.push(entry);
    }
    let mut dimensions = json!({});
    for name in WEIGHTS
        .map(|(field, _)| field)
        .into_iter()
        .chain(["weighted_score"])
    {
        let values = |cond: &str| {
            pairs
                .values()
                .map(|both| {
                    let row = both[cond];
                    if name == "weighted_score" {
                        weighted(row)
                    } else {
                        metric(row, name)
                    }
                })
                .collect()
        };
        dimensions[name] = dimension(values("baseline"), values("candidate"));
    }
    Ok(json!({"pairs":pairs.len(),"per_case":per_case,"dimensions":dimensions}))
}

fn usage_tokens(usage: &Value) -> Result<(Option<u64>, Option<u64>)> {
    if usage.is_null() {
        return Ok((None, None));
    }
    ensure!(usage.is_object(), "usage must be an object or null");
    for field in [
        "input_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
        "cached_input_tokens",
        "output_tokens",
    ] {
        ensure!(
            usage[field].is_null() || usage[field].is_u64(),
            "{field} must be a non-negative integer or null"
        );
    }
    // Claude's cache reads and writes are additional. Codex's cached input is a subset.
    let mut input = usage["input_tokens"].as_u64();
    for field in ["cache_creation_input_tokens", "cache_read_input_tokens"] {
        if let Some(value) = usage.get(field) {
            input = match input.zip(value.as_u64()) {
                Some((total, count)) => Some(
                    total
                        .checked_add(count)
                        .context("input token count overflow")?,
                ),
                None => None,
            };
        }
    }
    Ok((input, usage["output_tokens"].as_u64()))
}

fn total(values: impl Iterator<Item = Option<u64>>) -> Result<Option<u64>> {
    let mut sum = 0u64;
    for value in values {
        let Some(n) = value else {
            return Ok(None);
        };
        sum = sum.checked_add(n).context("token count overflow")?;
    }
    Ok(Some(sum))
}

fn totals(condition: &str, rows: &[&Value]) -> Result<Value> {
    let n = rows.len();
    let tokens = rows
        .iter()
        .map(|r| usage_tokens(&r["usage"]))
        .collect::<Result<Vec<_>>>()?;
    let input = total(tokens.iter().map(|(i, _)| *i))?;
    let output = total(tokens.iter().map(|(_, o)| *o))?;
    let chars = rows
        .iter()
        .filter_map(|r| r["response"].as_str())
        .map(|text| text.chars().count())
        .sum::<usize>();
    let unreported = rows.iter().filter(|r| r["cost_usd"].is_null()).count();
    let cost = (unreported == 0).then(|| sum(rows.iter().filter_map(|r| r["cost_usd"].as_f64())));
    ensure!(
        cost.is_none_or(f64::is_finite),
        "{condition}: cost total is not finite"
    );
    let mean = |v: u64| v as f64 / n as f64;
    let mut summary = json!({"rows":n,"input_tokens":input,"mean_input_tokens":input.map(mean),
        "output_tokens":output,"mean_output_tokens":output.map(mean),"cost_usd":cost,
        "response_chars":chars,"mean_response_chars":chars as f64/n as f64});
    if unreported > 0 {
        summary["cost_usd_unreported_rows"] = json!(unreported);
    }
    Ok(summary)
}

pub fn measure(rows: &[Value]) -> Result<Value> {
    let mut groups = Groups::new();
    let mut runners = BTreeSet::new();
    for (index, row) in (1..).zip(rows) {
        for field in ["case_id", "runner", "condition"] {
            ensure!(
                row[field].as_str().is_some_and(|s| !s.is_empty()),
                "Response {index}: {field} must be a non-empty string"
            );
        }
        let cond = row["condition"].as_str().context("missing condition")?;
        ensure!(
            super::CONDITIONS.contains(&cond),
            "Response {index}: unsupported condition"
        );
        ensure!(
            row["trial"].as_u64().is_some_and(|t| t > 0),
            "Response {index}: trial must be a positive integer"
        );
        ensure!(
            row["response"].is_string(),
            "Response {index}: response must be a string"
        );
        ensure!(
            row["cost_usd"].is_null()
                || row["cost_usd"]
                    .as_f64()
                    .is_some_and(|c| c.is_finite() && c >= 0.0),
            "Response {index}: cost_usd must be finite and non-negative"
        );
        ensure!(
            row["model"].is_null() || super::nonempty(&row["model"]),
            "Response {index}: model must be a non-empty string"
        );
        runners.insert(row["runner"].as_str().context("missing runner")?);
        groups.entry(cond).or_default().push(row);
    }
    ensure!(
        groups.contains_key("baseline") && groups.contains_key("candidate"),
        "Responses must include baseline and candidate conditions"
    );
    ensure!(
        runners.len() == 1,
        "Responses must use the same runner; found: {}",
        runners.into_iter().collect::<Vec<_>>().join(", ")
    );
    ensure!(
        rows.iter().all(|r| r["model"] == rows[0]["model"]),
        "Responses must report the same model on every row, or omit it on all rows"
    );
    check_pairing(&groups)?;
    let mut conditions = json!({});
    for (cond, items) in groups {
        conditions[cond] = totals(cond, &items)?;
    }
    let mut deltas = json!({});
    for (cond, report) in conditions.as_object().context("missing reports")? {
        if cond == "baseline" {
            continue;
        }
        let mut values = json!({});
        for field in [
            "input_tokens",
            "output_tokens",
            "cost_usd",
            "mean_response_chars",
        ] {
            let base = &conditions["baseline"][field];
            let delta = difference(&report[field], base);
            let percent = delta
                .as_f64()
                .zip(base.as_f64())
                .filter(|(_, b)| *b != 0.0)
                .map(|(d, b)| d / b * 100.0);
            values[field] = delta;
            values[format!("{field}_pct")] = json!(percent);
        }
        deltas[cond] = values;
    }
    Ok(
        json!({"runner":rows[0]["runner"],"model":rows[0]["model"],"conditions":conditions,"delta":deltas}),
    )
}
