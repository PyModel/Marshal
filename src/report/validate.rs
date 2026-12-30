//! Consistency checks on submitted fields. A well-formed record proves nothing about the work.
use super::model::{ActionKind, Expected, Kind, Observed, Report, SCHEMA_VERSION, State};
use std::collections::BTreeSet;

#[derive(Debug, Default)]
pub(super) struct Findings {
    /// The record cannot be rendered as a report. Use the readable fallback.
    pub invalid: Vec<String>,
    /// The record is readable, but its claimed outcome contradicts its own checks.
    pub conflicts: Vec<String>,
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

pub(super) fn outcome(expected: Expected, observed: Observed, verified: bool) -> &'static str {
    match (expected, observed) {
        (_, Observed::Running) => "is still running",
        (_, Observed::Blocked) => "is blocked",
        (_, Observed::NotRun) => "did not run",
        (_, Observed::Stale) => "has a result for an earlier revision",
        (_, Observed::Unknown) => "has an unknown result",
        (Expected::Pass, Observed::Pass) => "passed",
        (Expected::Pass, Observed::Fail) => "failed",
        (Expected::Fail, Observed::Pass) => "passed unexpectedly",
        (Expected::Fail, Observed::Fail) if verified => "failed as expected",
        (Expected::Fail, Observed::Fail) => "failed for a reason that is not verified",
    }
}

pub(super) fn check(report: &Report) -> Findings {
    let mut found = Findings::default();
    let mut bad = |message: String| found.invalid.push(message);
    if report.schema_version != SCHEMA_VERSION {
        bad(format!(
            "unknown schema_version {} (this build reads {SCHEMA_VERSION})",
            report.schema_version
        ));
    }
    if blank(&report.summary) {
        bad("summary needs text".into());
    }
    if let Some(legacy) = &report.legacy
        && (blank(&legacy.status) || blank(&legacy.action))
    {
        bad("status, headline and action must contain text".into());
    }
    for item in &report.items {
        if blank(&item.title) && blank(&item.text) {
            bad("each item needs a title or text".into());
        }
        if report.legacy.is_some() && (blank(&item.title) || blank(&item.status)) {
            bad("each work item needs a title and status".into());
        }
    }
    let mut ids = BTreeSet::new();
    for entry in &report.evidence {
        if blank(&entry.label) || blank(&entry.target) || entry.target.chars().any(char::is_control)
        {
            bad(
                "each evidence entry needs a label and a single-line target without control characters"
                    .into(),
            );
        }
        // Legacy evidence repeats the work ID for every artifact of that work item.
        if report.legacy.is_none() && !entry.id.is_empty() && !ids.insert(entry.id.as_str()) {
            bad(format!("duplicate evidence id `{}`", entry.id));
        }
    }
    let references = report
        .items
        .iter()
        .flat_map(|item| &item.evidence)
        .chain(report.checks.iter().flat_map(|check| &check.evidence));
    for reference in references {
        if !ids.contains(reference.as_str()) {
            bad(format!("unknown evidence reference `{reference}`"));
        }
    }
    for check in &report.checks {
        if blank(&check.label) {
            bad("each check needs a label".into());
        }
    }
    for tally in &report.tallies {
        let sum = tally
            .parts
            .iter()
            .try_fold(0u64, |sum, part| sum.checked_add(part.count));
        if blank(&tally.label)
            || tally.parts.is_empty()
            || tally.parts.iter().any(|p| blank(&p.label))
        {
            bad("each tally needs a label and labeled parts".into());
        } else if sum != Some(tally.total) {
            bad(format!(
                "counts do not reconcile for `{}`: the parts add up to {}, not {}",
                tally.label,
                sum.map_or("an overflow".into(), |n| n.to_string()),
                tally.total
            ));
        }
    }
    match &report.user_action {
        Some(action)
            if action.kind == ActionKind::Required
                && (blank(&action.request) || blank(&action.reason)) =>
        {
            bad("a required user action needs a concrete request and its reason".into());
        }
        Some(action) if action.kind == ActionKind::Optional && blank(&action.request) => {
            bad("an optional user action needs a request".into());
        }
        _ => {}
    }
    if report.kind == Kind::Question
        && report
            .user_action
            .as_ref()
            .is_none_or(|action| action.kind != ActionKind::Required)
    {
        bad("a question report needs a required user action".into());
    }
    if let Some(next) = &report.next
        && blank(&next.action)
    {
        bad("next needs an action".into());
    }
    if report.state == Some(State::Succeeded) {
        for check in &report.checks {
            if check.required_for_completion == Some(false) || check.satisfied() {
                continue;
            }
            let required = match check.required_for_completion {
                Some(_) => "a required check",
                None => "a check whose completion requirement is unknown",
            };
            found.conflicts.push(format!(
                "The report claims success, but {required} ({}) {}.",
                check.label.trim(),
                outcome(check.expected, check.observed, check.detection_verified())
            ));
        }
    }
    found
}
