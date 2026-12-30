//! The shared report model. One meaning for every host; hosts never see this as their UI.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(super) const SCHEMA_VERSION: u64 = 1;

macro_rules! words {
    ($(#[$meta:meta])* $name:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
        #[serde(rename_all = "snake_case")]
        pub(super) enum $name { $($variant),+ }
    };
}

words!(Kind {
    Progress,
    Final,
    Answer,
    Question
});
words!(DetailLevel { Summary, Full });
words!(State {
    Running,
    Waiting,
    Succeeded,
    Partial,
    Failed,
    Cancelled,
    Unknown,
});
words!(Section {
    Attention,
    Changes,
    Findings,
    Answer,
    Updates,
    Decisions,
});
words!(Severity {
    Info,
    Warning,
    Error
});
words!(Expected { Pass, Fail });
words!(Observed {
    Pass,
    Fail,
    Running,
    Blocked,
    NotRun,
    Stale,
    Unknown,
});
words!(ActionKind {
    None,
    Optional,
    Required,
    Unknown,
});
words!(Owner {
    Agent,
    User,
    External
});
words!(NextStatus { Planned, Running });
words!(
    /// Who established a reference: a tool result or the agent's own claim.
    Provenance {
        Tool,
        Agent,
        Unknown
    }
);

fn changes() -> Section {
    Section::Changes
}
fn pass() -> Expected {
    Expected::Pass
}
fn unknown() -> Observed {
    Observed::Unknown
}
fn planned() -> NextStatus {
    NextStatus::Planned
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Item {
    #[serde(default = "changes")]
    pub section: Section,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub id: String,
    /// Free-text label for the item, such as "in review". It is not a task state.
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub severity: Option<Severity>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub evidence: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    pub label: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub attempt_id: String,
    /// Absent or null means unknown. It never defaults to "not required".
    #[serde(default)]
    pub required_for_completion: Option<bool>,
    #[serde(default = "pass")]
    pub expected: Expected,
    #[serde(default = "unknown")]
    pub observed: Observed,
    #[serde(default)]
    pub expected_reason: String,
    #[serde(default)]
    pub observed_reason: String,
    /// The producer holds evidence that the observed failure is the intended one.
    #[serde(default)]
    pub reason_confirmed: bool,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub evidence: Vec<String>,
}

impl Check {
    /// An expected failure counts only when its reason is established with evidence.
    pub(super) fn detection_verified(&self) -> bool {
        self.reason_confirmed
            && !self.expected_reason.trim().is_empty()
            && !self.observed_reason.trim().is_empty()
            && !self.evidence.is_empty()
    }
    pub(super) fn satisfied(&self) -> bool {
        match (self.expected, self.observed) {
            (Expected::Pass, Observed::Pass) => true,
            (Expected::Fail, Observed::Fail) => self.detection_verified(),
            _ => false,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Part {
    pub label: String,
    pub count: u64,
}

/// Counts for one attempt and scope. The parts are mutually exclusive.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Tally {
    pub label: String,
    #[serde(default)]
    pub unit: String,
    pub total: u64,
    pub parts: Vec<Part>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UserAction {
    pub kind: ActionKind,
    #[serde(default)]
    pub request: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Next {
    pub owner: Owner,
    pub action: String,
    #[serde(default)]
    pub dependency: String,
    #[serde(default = "planned")]
    pub status: NextStatus,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence {
    #[serde(default)]
    pub id: String,
    pub label: String,
    pub target: String,
    #[serde(default)]
    pub provenance: Option<Provenance>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Report {
    pub schema_version: u64,
    pub kind: Kind,
    #[serde(default)]
    pub state: Option<State>,
    pub summary: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub checks: Vec<Check>,
    #[serde(default)]
    pub tallies: Vec<Tally>,
    #[serde(default)]
    pub user_action: Option<UserAction>,
    #[serde(default)]
    pub next: Option<Next>,
    #[serde(default)]
    pub evidence: Vec<Evidence>,
    #[serde(default)]
    pub details: String,
    /// What the user asked for. Absent means a summary.
    #[serde(default)]
    pub detail_level: Option<DetailLevel>,
    #[serde(default)]
    pub activity: Vec<String>,
    /// Host transport identity. The model must not invent these.
    #[serde(default)]
    pub run_id: String,
    #[serde(default)]
    pub seq: Option<u64>,
    #[serde(skip)]
    pub legacy: Option<Legacy>,
}

/// Labels from the first report format, kept verbatim because they carry no fixed semantics.
#[derive(Debug, Default)]
pub(super) struct Legacy {
    pub status: String,
    pub action: String,
    pub delivery: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyItem {
    title: String,
    #[serde(default)]
    id: String,
    status: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    detail: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyReport {
    status: String,
    headline: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    attention: Vec<LegacyItem>,
    #[serde(default)]
    updates: Vec<LegacyItem>,
    #[serde(default)]
    decisions: Vec<LegacyItem>,
    #[serde(default)]
    next: String,
    #[serde(default)]
    delivery: String,
    #[serde(default)]
    evidence: Vec<Evidence>,
    #[serde(default)]
    activity: Vec<String>,
}

impl LegacyReport {
    fn upgrade(self) -> Report {
        let mut items = Vec::new();
        for (section, group) in [
            (Section::Attention, self.attention),
            (Section::Updates, self.updates),
            (Section::Decisions, self.decisions),
        ] {
            items.extend(group.into_iter().map(|item| Item {
                section,
                title: item.title,
                id: item.id,
                status: item.status,
                severity: None,
                text: item.text,
                detail: item.detail,
                evidence: Vec::new(),
            }));
        }
        Report {
            schema_version: SCHEMA_VERSION,
            kind: Kind::Final,
            state: None,
            summary: self.headline,
            project: self.project,
            items,
            detail_level: None,
            checks: Vec::new(),
            tallies: Vec::new(),
            user_action: None,
            next: (!self.next.trim().is_empty()).then(|| Next {
                owner: Owner::Agent,
                action: self.next,
                dependency: String::new(),
                status: NextStatus::Planned,
            }),
            evidence: self.evidence,
            details: String::new(),
            activity: self.activity,
            run_id: String::new(),
            seq: None,
            legacy: Some(Legacy {
                status: self.status,
                // The first format documented this default; the new format never assumes it.
                action: self
                    .action
                    .unwrap_or_else(|| "No response requested.".into()),
                delivery: self.delivery,
            }),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FailureItem {
    pub title: String,
    pub text: String,
}

#[derive(Debug)]
pub(super) enum Event {
    Report(Box<Report>),
    Progress(String),
    Activity(String),
    Failure(FailureItem),
}

#[derive(Debug)]
pub(super) struct Envelope {
    pub event: Event,
    pub run_id: String,
    pub seq: Option<u64>,
}

fn text(value: &Value, name: &str) -> Result<String> {
    let text = value
        .as_str()
        .with_context(|| format!("{name} must be a string"))?;
    if text.trim().is_empty() {
        bail!("{name} needs text");
    }
    Ok(text.to_owned())
}

/// Choose the record type from its key, so that an error names the actual problem.
pub(super) fn parse(value: Value) -> Result<Envelope> {
    let Value::Object(mut map) = value else {
        bail!("a report or event must be a JSON object");
    };
    let kinds: Vec<&str> = ["progress", "activity", "failure"]
        .into_iter()
        .filter(|key| map.contains_key(*key))
        .collect();
    let report = map.contains_key("schema_version") || map.contains_key("headline");
    if kinds.len() + usize::from(report) > 1 {
        bail!("ambiguous record: use one of progress, activity, failure or a report per object");
    }
    if let Some(&kind) = kinds.first() {
        let body = map.remove(kind).expect("key present");
        let run_id = match map.remove("run_id") {
            Some(Value::String(id)) => id,
            None => String::new(),
            Some(_) => bail!("run_id must be a string"),
        };
        let seq = match map.remove("seq") {
            Some(value) => Some(
                value
                    .as_u64()
                    .context("seq must be a non-negative integer")?,
            ),
            None => None,
        };
        if let Some(extra) = map.keys().next() {
            bail!("unknown field `{extra}` in a {kind} event");
        }
        let event = match kind {
            "progress" => Event::Progress(text(&body, "progress")?),
            "activity" => Event::Activity(text(&body, "activity")?),
            _ => {
                let failure: FailureItem =
                    serde_json::from_value(body).context("invalid failure event")?;
                if failure.title.trim().is_empty() || failure.text.trim().is_empty() {
                    bail!("failures need a title and an explanation");
                }
                Event::Failure(failure)
            }
        };
        return Ok(Envelope { event, run_id, seq });
    }
    let report = if map.contains_key("schema_version") {
        serde_json::from_value::<Report>(Value::Object(map)).context("invalid report")?
    } else if map.contains_key("headline") {
        serde_json::from_value::<LegacyReport>(Value::Object(map))
            .context("invalid report")?
            .upgrade()
    } else {
        bail!(
            "unrecognized record: expected a report with schema_version, or a progress, activity or failure event"
        );
    };
    Ok(Envelope {
        run_id: report.run_id.clone(),
        seq: report.seq,
        event: Event::Report(Box::new(report)),
    })
}
