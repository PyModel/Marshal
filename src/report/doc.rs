//! Turn an accepted report, or what survives of a rejected one, into ordered blocks.
use super::layout::{Block, Style, Tone, label_tone, span};
use super::model::{
    ActionKind, Check, DetailLevel, Expected, FailureItem, Item, Kind, NextStatus, Observed, Owner,
    Provenance, Report, Section, Severity, State,
};
use super::validate::Findings;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use unicode_width::UnicodeWidthStr;

pub(super) struct View {
    /// The reader asked this command for the second layer.
    pub details: bool,
    /// Display columns of the page.
    pub width: usize,
}

/// The first view selects; the full view keeps every supplied fact.
///
/// The level follows what the reader or the report asked for. A pipe, a file or a missing
/// terminal says nothing about how much the reader wants to see.
fn full(report: &Report, view: &View) -> bool {
    view.details || report.detail_level == Some(DetailLevel::Full)
}

fn state_label(state: State) -> (&'static str, Tone) {
    match state {
        State::Running => ("RUNNING", Tone::Active),
        State::Waiting => ("WAITING", Tone::Warn),
        State::Succeeded => ("SUCCEEDED", Tone::Good),
        State::Partial => ("PARTIAL", Tone::Warn),
        State::Failed => ("FAILED", Tone::Bad),
        State::Cancelled => ("CANCELLED", Tone::Warn),
        State::Unknown => ("OUTCOME UNKNOWN", Tone::Warn),
    }
}

/// A negative test that fails as intended is a good result, not a product failure.
fn check_label(check: &Check) -> (&'static str, Tone) {
    match (check.expected, check.observed) {
        (_, Observed::Running) => ("RUNNING", Tone::Active),
        (_, Observed::Blocked) => ("BLOCKED", Tone::Warn),
        (_, Observed::NotRun) => ("NOT RUN", Tone::Warn),
        (_, Observed::Stale) => ("STALE", Tone::Warn),
        (_, Observed::Unknown) => ("RESULT UNKNOWN", Tone::Warn),
        (Expected::Pass, Observed::Pass) => ("PASSED", Tone::Good),
        (Expected::Pass, Observed::Fail) => ("FAILED", Tone::Bad),
        (Expected::Fail, Observed::Pass) => ("UNEXPECTED PASS", Tone::Warn),
        (Expected::Fail, Observed::Fail) if check.detection_verified() => {
            ("FAILED AS EXPECTED", Tone::Good)
        }
        (Expected::Fail, Observed::Fail) => ("FAILED, REASON UNVERIFIED", Tone::Warn),
    }
}

fn heading(section: Section) -> &'static str {
    match section {
        Section::Attention => "Needs attention",
        Section::Changes => "Changes",
        Section::Findings => "Findings",
        Section::Answer => "Answer",
        Section::Updates => "Other updates",
        Section::Decisions => "Decisions",
    }
}

/// A reference that repeats an earlier one exactly is shown once.
/// What the blocks need to know about the evidence and the checks, computed once per report.
struct Index<'a> {
    /// The printed name of each evidence entry.
    names: Vec<String>,
    /// An entry that repeats an earlier one: same label, id and target.
    repeated: Vec<bool>,
    /// The first entry with each id.
    by_id: HashMap<&'a str, usize>,
    /// Check labels that have more than one attempt.
    retried: HashSet<&'a str>,
}

impl<'a> Index<'a> {
    fn new(report: &'a Report) -> Self {
        let mut seen = HashSet::new();
        let repeated: Vec<bool> = report
            .evidence
            .iter()
            .map(|entry| {
                !seen.insert((entry.label.trim(), entry.id.as_str(), entry.target.as_str()))
            })
            .collect();
        let mut twins: HashMap<(&str, &str), usize> = HashMap::new();
        let mut by_id = HashMap::new();
        for (index, entry) in report.evidence.iter().enumerate() {
            if !repeated[index] {
                *twins
                    .entry((entry.label.trim(), entry.id.as_str()))
                    .or_default() += 1;
            }
            by_id.entry(entry.id.as_str()).or_insert(index);
        }
        let names = report
            .evidence
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let mut label = entry.label.trim().to_owned();
                if !entry.id.is_empty() {
                    label.push_str(&format!(" · {}", entry.id));
                }
                // Identical names stay distinct, so each exact target remains recoverable.
                if twins
                    .get(&(entry.label.trim(), entry.id.as_str()))
                    .copied()
                    .unwrap_or(0)
                    > 1
                {
                    label.push_str(&format!(" [{}]", index + 1));
                }
                label
            })
            .collect();
        let mut attempts: HashMap<&str, &str> = HashMap::new();
        let mut retried = HashSet::new();
        for check in &report.checks {
            let attempt = check.attempt_id.trim();
            if *attempts.entry(check.label.as_str()).or_insert(attempt) != attempt {
                retried.insert(check.label.as_str());
            }
        }
        Self {
            names,
            repeated,
            by_id,
            retried,
        }
    }

    fn cited(&self, ids: &[String]) -> Option<(String, Style)> {
        let found: Vec<&str> = ids
            .iter()
            .filter_map(|id| self.by_id.get(id.as_str()))
            .map(|index| self.names[*index].as_str())
            .collect();
        (!found.is_empty()).then(|| (format!("Evidence: {}", found.join(", ")), Style::Muted))
    }
}

fn item_block(report: &Report, index: &Index, item: &Item, view: &View) -> Block {
    let mut spans = Vec::new();
    if !item.title.trim().is_empty() {
        spans.push(span(item.title.as_str(), Style::Title));
    }
    if !item.id.trim().is_empty() {
        spans.push(span(format!("· {}", item.id), Style::Muted));
    }
    let tone = match item.severity {
        Some(Severity::Error) => Tone::Bad,
        Some(Severity::Warning) => Tone::Warn,
        _ => label_tone(&item.status),
    };
    let word = match item.severity {
        _ if !item.status.trim().is_empty() => item.status.to_uppercase(),
        Some(Severity::Error) => "ERROR".into(),
        Some(Severity::Warning) => "WARNING".into(),
        _ => String::new(),
    };
    let plain = word.is_empty();
    if !word.is_empty() {
        // The separator keeps the label distinct from the title without color.
        if !spans.is_empty() {
            spans.push(span("·", Style::Muted));
        }
        spans.push(span(word, Style::Status(tone)));
    }
    let mut body = Vec::new();
    if spans.is_empty() {
        // A bullet without a title leads with its first line.
        let (first, rest) = item.text.split_once('\n').unwrap_or((&item.text, ""));
        spans.push(span(first, Style::Text));
        if !rest.trim().is_empty() {
            body.push((rest.to_owned(), Style::Text));
        }
    } else if plain && item.id.trim().is_empty() && !item.text.trim().contains('\n') {
        // A short label and its point read as one bullet.
        if !item.text.trim().is_empty() {
            spans.push(span("·", Style::Muted));
            spans.push(span(item.text.trim(), Style::Text));
        }
    } else if !item.text.trim().is_empty() {
        body.push((item.text.clone(), Style::Text));
    }
    if full(report, view) && !item.detail.trim().is_empty() {
        body.push((item.detail.clone(), Style::Muted));
    }
    if full(report, view) {
        body.extend(index.cited(&item.evidence));
    }
    Block::Bullet(spans, body)
}

fn check_block(report: &Report, index: &Index, check: &Check, view: &View) -> Block {
    let (label, tone) = check_label(check);
    let mut spans = vec![span(check.label.as_str(), Style::Title)];
    if !check.scope.trim().is_empty() {
        spans.push(span(format!("· {}", check.scope), Style::Muted));
    }
    spans.push(span("·", Style::Muted));
    spans.push(span(label, Style::Status(tone)));
    // The attempt stays on the result line, so two attempts of one check cannot be confused.
    let attempt = check.attempt_id.trim();
    let retried = index.retried.contains(check.label.as_str());
    if !attempt.is_empty() && (retried || full(report, view)) {
        spans.push(span(format!("· Attempt {attempt}"), Style::Muted));
    }
    let mut body = Vec::new();
    if !check.text.trim().is_empty() {
        body.push((check.text.clone(), Style::Text));
    }
    // A failure that was expected needs both reasons before it counts as a detection.
    let failed_negative = check.expected == Expected::Fail && check.observed == Observed::Fail;
    for (name, reason) in [
        ("Expected reason", &check.expected_reason),
        ("Observed reason", &check.observed_reason),
    ] {
        let reason = reason.trim();
        // The label already says that a verified detection failed as expected.
        if !reason.is_empty() && (full(report, view) || !check.detection_verified()) {
            body.push((format!("{name}: {reason}"), Style::Text));
        } else if reason.is_empty() && failed_negative {
            body.push((format!("{name}: not stated"), Style::Text));
        }
    }
    if failed_negative && !check.detection_verified() {
        body.push((
            "The intended detection is not verified: it needs both reasons, cited evidence and a confirmed match."
                .into(),
            Style::Text,
        ));
    }
    // An answer has no task to complete, so the note would only add words.
    match check.required_for_completion {
        _ if report.state.is_none() && report.legacy.is_none() => {}
        Some(false) => spans.push(span("· not required for completion", Style::Muted)),
        None if !check.satisfied() => {
            spans.push(span("· completion requirement unknown", Style::Muted));
        }
        _ => {}
    }
    if full(report, view) {
        body.extend(index.cited(&check.evidence));
    }
    Block::Bullet(spans, body)
}

fn action_blocks(report: &Report, blocks: &mut Vec<Block>) {
    let label = |text: &str, style| span(text, style);
    if let Some(legacy) = &report.legacy {
        blocks.push(Block::Line(vec![
            label("Your action:", Style::Muted),
            span(legacy.action.as_str(), Style::Text),
        ]));
        return;
    }
    match &report.user_action {
        Some(action) if action.kind == ActionKind::Required => {
            blocks.push(Block::Line(vec![
                label("Your action · REQUIRED:", Style::Status(Tone::Warn)),
                span(action.request.as_str(), Style::Title),
            ]));
            blocks.push(Block::Line(vec![
                label("Why:", Style::Muted),
                span(action.reason.as_str(), Style::Text),
            ]));
        }
        Some(action) if action.kind == ActionKind::Optional => {
            blocks.push(Block::Line(vec![
                label("Your action · optional:", Style::Muted),
                span(action.request.as_str(), Style::Text),
            ]));
            if !action.reason.trim().is_empty() {
                blocks.push(Block::Line(vec![
                    label("Why:", Style::Muted),
                    span(action.reason.as_str(), Style::Text),
                ]));
            }
        }
        Some(action) if action.kind == ActionKind::None => {}
        // Missing action data is unknown. It is never shown as "no action required".
        _ if matches!(report.kind, Kind::Final | Kind::Question) => {
            blocks.push(Block::Line(vec![
                label("Your action:", Style::Muted),
                span("not stated in the report.", Style::Text),
            ]));
        }
        _ => {}
    }
}

pub(super) fn report(report: &Report, findings: &Findings, view: &View) -> Vec<Block> {
    let index = Index::new(report);
    let names = &index.names;
    let mut blocks = Vec::new();
    let conflict = findings.conflicts.first();
    let badge = if conflict.is_some() {
        Some(("CONFLICT".to_owned(), Tone::Bad))
    } else if let Some(legacy) = &report.legacy {
        Some((legacy.status.to_uppercase(), label_tone(&legacy.status)))
    } else {
        match (report.kind, report.state) {
            (Kind::Question, _) => Some(("INPUT NEEDED".to_owned(), Tone::Warn)),
            (_, Some(state)) => Some((state_label(state).0.to_owned(), state_label(state).1)),
            // An absent required state is unknown, not succeeded.
            (Kind::Final, None) => Some(("OUTCOME UNKNOWN".to_owned(), Tone::Warn)),
            (Kind::Progress | Kind::Answer, None) => None,
        }
    };
    let mut head = Vec::new();
    if let Some((text, tone)) = badge {
        head.push(span(text, Style::Badge(tone)));
        head.push(span("—", Style::Muted));
    }
    head.push(span(
        conflict.map_or(report.summary.as_str(), String::as_str),
        Style::Title,
    ));
    blocks.push(Block::Head(head));
    for extra in findings.conflicts.iter().skip(1) {
        blocks.push(Block::Line(vec![span(extra.as_str(), Style::Text)]));
    }
    action_blocks(report, &mut blocks);
    if !report.project.trim().is_empty() {
        blocks.push(Block::Line(vec![
            span("Marshal /", Style::Muted),
            span(report.project.as_str(), Style::Title),
        ]));
    }
    for section in [
        Section::Attention,
        Section::Changes,
        Section::Findings,
        Section::Answer,
        Section::Updates,
        Section::Decisions,
    ] {
        let items: Vec<_> = report
            .items
            .iter()
            .filter(|item| item.section == section)
            .collect();
        if items.is_empty() {
            continue;
        }
        blocks.push(Block::Blank);
        blocks.push(Block::Heading(heading(section).into()));
        blocks.extend(
            items
                .into_iter()
                .map(|item| item_block(report, &index, item, view)),
        );
    }
    if !report.checks.is_empty() || !report.tallies.is_empty() {
        blocks.push(Block::Blank);
        blocks.push(Block::Heading("Verification".into()));
        blocks.extend(
            report
                .checks
                .iter()
                .map(|check| check_block(report, &index, check, view)),
        );
        for tally in &report.tallies {
            let parts: Vec<String> = tally
                .parts
                .iter()
                .map(|part| format!("{} {}", part.count, part.label.trim()))
                .collect();
            let unit = tally.unit.trim();
            let gap = if unit.is_empty() { "" } else { " " };
            blocks.push(Block::Bullet(
                vec![
                    span(format!("{}:", tally.label.trim()), Style::Title),
                    span(
                        format!("{}{gap}{unit} = {}", tally.total, parts.join(" + ")),
                        Style::Text,
                    ),
                ],
                Vec::new(),
            ));
        }
    }
    if let Some(next) = &report.next {
        let owner = match next.owner {
            Owner::Agent => "Agent",
            Owner::User => "You",
            Owner::External => "External",
        };
        let spans = vec![span(next.action.as_str(), Style::Text)];
        // Planned work and running work are different claims.
        let status = match (&report.legacy, next.status) {
            (Some(_), _) => "",
            (None, NextStatus::Planned) => " · planned, not running",
            (None, NextStatus::Running) => " · running",
        };
        let mut body = Vec::new();
        if !next.dependency.trim().is_empty() {
            body.push((format!("Depends on: {}", next.dependency), Style::Text));
        }
        blocks.push(Block::Blank);
        blocks.push(Block::Heading(format!("Next · {owner}{status}")));
        blocks.push(Block::Bullet(spans, body));
    }
    if let Some(legacy) = &report.legacy
        && !legacy.delivery.trim().is_empty()
    {
        blocks.push(Block::Line(vec![
            span("Delivery:", Style::Muted),
            span(legacy.delivery.as_str(), Style::Text),
        ]));
    }
    if !report.details.trim().is_empty() || conflict.is_some() {
        blocks.push(Block::Blank);
        blocks.push(Block::Heading("Details".into()));
        if conflict.is_some() {
            // Keep the original explanation, attributed, without accepting its claim.
            blocks.push(Block::Line(vec![
                span("Agent-reported summary, not accepted:", Style::Muted),
                span(report.summary.as_str(), Style::Text),
            ]));
        }
        if !report.details.trim().is_empty() {
            if full(report, view) {
                blocks.push(Block::Body(report.details.clone()));
            } else {
                let lines = report.details.trim().lines().count();
                let noun = if lines == 1 { "line" } else { "lines" };
                blocks.push(Block::Line(vec![span(
                    format!("{lines} {noun} not shown. Use --details to include them."),
                    Style::Muted,
                )]));
            }
        }
    }
    if !report.evidence.is_empty() || !report.activity.is_empty() {
        blocks.push(Block::Blank);
        blocks.push(Block::Rule);
    }
    if !report.evidence.is_empty() {
        let shown: Vec<usize> = (0..report.evidence.len())
            .filter(|entry| !index.repeated[*entry])
            .collect();
        if full(report, view) {
            // Each exact target appears once, under its label.
            blocks.push(Block::Heading("Evidence".into()));
            for &index in &shown {
                let entry = &report.evidence[index];
                let mut spans = vec![span(names[index].as_str(), Style::Muted)];
                match entry.provenance {
                    Some(Provenance::Tool) => spans.push(span("(tool result)", Style::Muted)),
                    Some(Provenance::Agent) => spans.push(span("(agent-reported)", Style::Muted)),
                    Some(Provenance::Unknown) | None => {}
                }
                let target = super::layout::clean(&entry.target);
                let used: usize = spans.iter().map(|part| part.text.width() + 1).sum();
                if used + 3 + target.width() <= view.width {
                    // A short target shares the line. A long one keeps its own, unwrapped.
                    spans.push(span("·", Style::Muted));
                    spans.push(span(target, Style::Text));
                    blocks.push(Block::Bullet(spans, Vec::new()));
                } else {
                    blocks.push(Block::Bullet(spans, Vec::new()));
                    blocks.push(Block::Exact(target));
                }
            }
        } else {
            let mut line = vec![span("Evidence:", Style::Title)];
            for (position, &index) in shown.iter().enumerate() {
                let entry = &report.evidence[index];
                if position != 0 {
                    line.push(span("·", Style::Muted));
                }
                let mut label = span(names[index].as_str(), Style::Muted);
                // Link only supplied web targets. Relative paths belong to the producer.
                if entry.target.starts_with("https://")
                    && !entry.target.chars().any(char::is_whitespace)
                {
                    label.link = Some(entry.target.clone());
                }
                line.push(label);
            }
            line.push(span("(--details lists the exact targets)", Style::Muted));
            blocks.push(Block::Line(line));
        }
    }
    if !report.activity.is_empty() {
        if full(report, view) {
            blocks.push(Block::Heading("Activity".into()));
            blocks.extend(
                report
                    .activity
                    .iter()
                    .map(|entry| Block::Bullet(vec![span(entry.as_str(), Style::Text)], vec![])),
            );
        } else {
            blocks.push(activity_count(report.activity.len()));
        }
    }
    blocks
}

pub(super) fn activity_count(count: usize) -> Block {
    let noun = if count == 1 { "event" } else { "events" };
    Block::Line(vec![span(
        format!("Activity: {count} routine {noun} hidden. Use --details to list them."),
        Style::Muted,
    )])
}

pub(super) fn failure(item: &FailureItem) -> Block {
    Block::Bullet(
        vec![
            span(item.title.as_str(), Style::Title),
            span("FAILED", Style::Status(Tone::Bad)),
        ],
        vec![(item.text.clone(), Style::Text)],
    )
}

pub(super) fn notice(text: impl Into<String>) -> Block {
    Block::Line(vec![
        span("Format notice:", Style::Status(Tone::Warn)),
        span(text, Style::Text),
    ])
}

fn string<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    path.iter()
        .try_fold(value, |value, key| value.get(key))?
        .as_str()
        .filter(|text| !text.trim().is_empty())
}

/// A record that failed validation. Show what survives; never a success and never the raw payload.
pub(super) fn incomplete(reasons: &[String], record: Option<&Value>) -> Vec<Block> {
    let mut blocks = vec![Block::Head(vec![
        span("REPORT INCOMPLETE", Style::Badge(Tone::Warn)),
        span("—", Style::Muted),
        span(
            "The report could not be validated. The outcome is unknown.",
            Style::Title,
        ),
    ])];
    for reason in reasons {
        blocks.push(notice(reason.as_str()));
    }
    let Some(record) = record else {
        return blocks;
    };
    if let Some(request) = string(record, &["user_action", "request"]) {
        blocks.push(Block::Line(vec![
            span("Your action, as reported:", Style::Status(Tone::Warn)),
            span(request, Style::Text),
        ]));
        if let Some(reason) = string(record, &["user_action", "reason"]) {
            blocks.push(Block::Line(vec![
                span("Why:", Style::Muted),
                span(reason, Style::Text),
            ]));
        }
    } else if let Some(action) = string(record, &["action"]) {
        blocks.push(Block::Line(vec![
            span("Your action, as reported:", Style::Muted),
            span(action, Style::Text),
        ]));
    }
    if let Some(summary) = string(record, &["summary"]).or_else(|| string(record, &["headline"])) {
        blocks.push(Block::Line(vec![
            span("Agent-reported summary, not verified:", Style::Muted),
            span(summary, Style::Text),
        ]));
    }
    blocks
}

/// A complete prose reply that is not a report. Show it as text with a short notice.
pub(super) fn prose(reason: &str, text: &str) -> Vec<Block> {
    vec![
        notice(format!("{reason} The reply is shown as received.")),
        Block::Blank,
        Block::Body(text.to_owned()),
    ]
}
