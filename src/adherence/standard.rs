//! Deterministic rules of the Marshal reporting standard (`marshal-report`).
use super::{
    Rule, finding,
    text::{self, Item, Kind, Line},
};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

const EMPTY: Rule = ("report-empty-response", "empty");
const PREAMBLE: Rule = ("report-preamble", "opener");
const HEADING_ONLY: Rule = ("report-heading-only", "empty");
const SECTION_ORDER: Rule = ("report-section-order", "structure");
const EMPTY_SECTION: Rule = ("report-empty-section", "structure");
const NESTING: Rule = ("report-nested-bullets", "structure");
const CLOSER: Rule = ("report-closing-pleasantry", "closer");
const CONFLICT: Rule = ("report-success-conflict", "claim");
pub(super) const RULES: &[Rule] = &[
    EMPTY,
    PREAMBLE,
    HEADING_ONLY,
    SECTION_ORDER,
    EMPTY_SECTION,
    NESTING,
    CLOSER,
    CONFLICT,
];

const VERIFICATION: usize = 3;
const LABELS: [(&str, usize); 8] = [
    ("Your action", 0),
    ("Needs attention", 1),
    ("Changes", 2),
    ("Findings", 2),
    ("Answer", 2),
    ("Verification", VERIFICATION),
    ("Next", 4),
    ("Evidence", 5),
];

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Heading(usize),
    Bold,
    Bullet,
}

struct Section {
    line: usize,
    /// `None` for `Verified` and `Not run`, which carry results without ordering constraints.
    label: Option<&'static str>,
    rank: usize,
    form: Form,
    /// Content after the label on the same line.
    rest: String,
    /// A labelled bullet that is content of a heading or bold section.
    inside: bool,
    /// True when the label itself signals unrun checks (e.g. `Not run`).
    unresolved_label: bool,
}

fn sections(lines: &[Line]) -> Vec<Section> {
    static FORMS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
        let names = LABELS.map(|(name, _)| name).join("|");
        let label = format!("(?P<label>{names}|Verified|Not run)");
        [
            format!(
                r"(?i)^#+[ \t]+[^\p{{L}}\p{{N}}]*{label}[*_]*(?::|[ \t]+[—–·-][ \t]|[ \t#]*$)[*_ \t]*(?P<rest>.*)$"
            ),
            format!(
                r"(?i)^(?:\*\*|__){label}(?::(?:\*\*|__)|(?:\*\*|__)(?::|[ \t]+[—–·-][ \t]|[ \t]*$))[ \t]*(?P<rest>.*)$"
            ),
            format!(r"(?i)^{label}(?::|[ \t]+[—–·-][ \t])[ \t]*(?P<rest>.*)$"),
        ]
        .map(|s| Regex::new(&s).expect("section label"))
    });
    let [heading, bold, plain] = &*FORMS;
    let mut output: Vec<Section> = Vec::new();
    let mut in_block = false;
    for (i, line) in lines.iter().enumerate() {
        let (form, found) = if let Some(level) = line.heading() {
            (Form::Heading(level), heading.captures(&line.text))
        } else if line.item == Some(Item::Bullet) {
            let text = line.text[1..].trim_start();
            let found = bold.captures(text).or_else(|| plain.captures(text));
            (Form::Bullet, found)
        } else {
            (Form::Bold, bold.captures(&line.text))
        };
        let Some(found) = found else { continue };
        let known = LABELS
            .into_iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&found["label"]));
        let bullet = form == Form::Bullet;
        output.push(Section {
            line: i,
            label: known.map(|(name, _)| name),
            rank: known.map_or(VERIFICATION, |(_, rank)| rank),
            form,
            rest: found["rest"].to_owned(),
            inside: bullet && (in_block || line.indent > 1),
            unresolved_label: found["label"].eq_ignore_ascii_case("Not run"),
        });
        in_block |= !bullet && known.is_some();
    }
    output
}

fn standalone_bold(text: &str) -> bool {
    static BOLD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:\*\*(?P<a1>[^*\n]+)\*\*|__(?P<a2>[^_\n]+)__):?[ \t]*$")
            .expect("standalone bold")
    });
    let Some(caps) = BOLD.captures(text) else {
        return false;
    };
    let inner = caps
        .name("a1")
        .or_else(|| caps.name("a2"))
        .map_or("", |m| m.as_str())
        .trim();
    !inner.is_empty()
        && !inner.ends_with(['.', '!', '?'])
        && inner.split_whitespace().count() <= 4
        && !is_unresolved(inner)
}

impl Section {
    /// Whether `lines[index]` starts something that this section does not contain.
    fn ends_at(&self, lines: &[Line], index: usize, sections: &[Section]) -> bool {
        let line = &lines[index];
        let sibling = sections.iter().any(|s| {
            s.line == index && s.form != Form::Bullet && (s.label.is_some() || s.unresolved_label)
        });
        sibling
            || match self.form {
                Form::Heading(own) => line.heading().is_some_and(|level| level <= own),
                Form::Bold => {
                    line.heading().is_some()
                        || (line.indent <= lines[self.line].indent
                            && lines[index - 1].kind == Kind::Blank
                            && standalone_bold(&line.text))
                }
                Form::Bullet => {
                    let starts_new = line.item.is_some() || lines[index - 1].kind == Kind::Blank;
                    line.heading().is_some()
                        || (starts_new && line.indent <= lines[self.line].indent)
                }
            }
    }

    fn is_empty(&self, lines: &[Line], sections: &[Section]) -> bool {
        self.rest.trim().is_empty()
            && (self.line + 1..lines.len())
                .find(|&i| lines[i].kind != Kind::Blank && !lines[i].thematic_break)
                .is_none_or(|i| self.ends_at(lines, i, sections))
    }

    fn content(&self, lines: &[Line], sections: &[Section]) -> String {
        let mut content = self.rest.clone();
        for (i, line) in lines.iter().enumerate().skip(self.line + 1) {
            if line.kind != Kind::Blank && self.ends_at(lines, i, sections) {
                break;
            }
            content.push('\n');
            content.push_str(&line.text);
        }
        content
    }
}

fn structure(lines: &[Line], sections: &[Section]) -> Vec<Value> {
    let mut findings = Vec::new();
    let mut furthest: Option<(usize, &str)> = None;
    for section in sections.iter().filter(|s| !s.inside) {
        let Some(label) = section.label else { continue };
        match furthest {
            Some((rank, before)) if section.rank < rank => {
                let value = format!("{label} after {before}");
                findings.push(finding(SECTION_ORDER, &value, section.line + 1));
            }
            _ => furthest = Some((section.rank, label)),
        }
        if section.is_empty(lines, sections) {
            findings.push(finding(EMPTY_SECTION, label, section.line + 1));
        }
    }
    findings
}

fn deep_bullets(lines: &[Line]) -> Vec<Value> {
    let mut levels: Vec<usize> = Vec::new();
    let mut findings = Vec::new();
    let mut paragraph_open = false;
    for (i, line) in lines.iter().enumerate() {
        match line.kind {
            Kind::Blank => {
                paragraph_open = false;
                continue;
            }
            Kind::Fenced => continue,
            _ => {}
        }
        if paragraph_open && line.is_plain() {
            continue;
        }
        paragraph_open = line.item.is_some() || line.is_plain();
        if line.item.is_none() {
            levels.retain(|&indent| indent < line.indent);
            continue;
        }
        while levels.last().is_some_and(|&indent| indent > line.indent) {
            levels.pop();
        }
        // One extra space is a misaligned sibling, not a new level.
        if levels
            .last()
            .is_none_or(|&indent| line.indent >= indent + 2)
        {
            levels.push(line.indent);
            if levels.len() > 2 {
                let value = format!("list level {} (cap 2)", levels.len());
                findings.push(finding(NESTING, &value, i + 1));
            }
        }
    }
    findings
}

/// Whether verification results name a check that failed, did not run or has no result yet.
fn is_unresolved(results: &str) -> bool {
    const STATUS: &str = r"(?:fail(?:s|ed|ing|ures?)|pending|unknown|unverified|skipped|blocked|cancell?ed|timed\s+out|queued)";
    static RESOLVED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?ix)\b(?:0|zero|no|none|nothing|never|without)\s+(?:[a-z]+\s+){{0,3}}?{STATUS}\b
              | \bnot\s+{STATUS}\b
              | \bexpected\s+(?:[a-z]+\s+)?fail(?:s|ed|ing|ures?)\b
              | \b\d+\s+(?:tests?\s+)?skipped\b
              | \bfail(?:s|ed|ing)\s+(?:before|when|without|prior\s+to)\b"
        ))
        .expect("resolved results")
    });
    static UNRESOLVED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?ix)\b(?:{STATUS}|(?-i:FAIL)|(?:not|never|didn['’]t|hasn['’]t|haven['’]t)[\s_]+(?:yet\s+)?(?:been\s+)?(?:run|verified|checked|tested|finished|completed?)|still\s+running|(?:ci|checks?|tests?|suites?|builds?|jobs?|runs?|pipelines?|workflows?|verifications?|lint(?:ing)?|probes?|retr(?:y|ies))(?:\s+(?:checks?|tests?|suites?|builds?|jobs?|runs?))?\s+(?:is|are)\s+(?:now\s+|currently\s+)?running)\b"
        ))
        .expect("unresolved results")
    });
    UNRESOLVED.is_match(&RESOLVED.replace_all(results, " "))
}

/// Whether a `Not run` section lists actual skipped/unrun checks (rather than `None`).
fn has_not_run_items(content: &str) -> bool {
    static EMPTY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:[-*•]\s*)?(?:none|nothing|n/a|0)\.?$").expect("empty not run")
    });
    let trimmed = content.trim();
    !trimmed.is_empty() && !EMPTY.is_match(trimmed)
}

/// The unqualified success phrase that opens the response, if there is one.
fn success_claim(lines: &[Line], first: usize) -> Option<&str> {
    static SUCCESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?ix)^(?:
                all\s+(?:done|green)\b
              | (?:all|every)\s+(?:of\s+)?(?:the\s+)?(?:[a-z0-9]+\s+)?(?:tests?|checks?)\s+(?:(?:have|has|are|is|now)\s+)*(?:pass(?:es|ed|ing)?|green|succeed(?:ed|s)?)\b
              | everything\s+(?:(?:is|now|has)\s+)*(?:works?|working|pass(?:es|ed|ing)?|done|fixed|green|complete)\b
              | (?:(?:the\s+)?(?:task|work|implementation|change|fix)\s+)?(?:(?:is|was|has)\s+)?(?:completed|finished|done)\s+successfully\b
              | successfully\s+(?:completed|finished|done)\b
              | (?:done|success)[.!]*[*_\s]*$
            )",
        )
        .expect("success claim")
    });
    static QUALIFIER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:but|except|however|although|though|pending|fail\w*|not|unknown|unverified|skipped|blocked|other\s+than|apart\s+from|aside\s+from|until|unless|only|locally|remains?|still)\b|n['’]t\b").expect("claim qualifier")
    });
    let found = SUCCESS.find(lines[first].words())?;
    let wrapped = lines[first + 1..].iter().take_while(|line| line.is_plain());
    let qualified = std::iter::once(&lines[first])
        .chain(wrapped)
        .any(|line| QUALIFIER.is_match(&line.text));
    (!qualified).then_some(found.as_str())
}

pub(super) fn check(response: &str) -> Vec<Value> {
    static PREAMBLES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?ix)^(?:
                (?:great|good|excellent)\s+question\b
              | let\s+me\b | i['’]ll\b | here(?:['’]s|\s+is|\s+are)\b
              | looking\s+at\s+your\b | to\s+answer\s+your\s+question\b
              | sure[*_]*(?:\s*[!,.:;—–]|\s+-\s|\s*$)
              | sure\s+thing\s*[!,.]
              | (?:certainly|absolutely|of\s+course|got\s+it|okay|ok|understood|no\s+problem|will\s+do|thanks|thank\s+you)\s*(?:[!,.]|$)
              | (?:hi|hello|hey|greetings)(?:\s+(?:there|again|all|everyone|team))?\s*(?:[!,.]|$)
            )",
        )
        .expect("preamble expression")
    });
    let lines = text::parse(response);
    let Some(first) = lines.iter().position(|line| line.kind != Kind::Blank) else {
        return vec![finding(EMPTY, "empty response", 1)];
    };
    let mut findings = Vec::new();
    if let Some(found) = PREAMBLES.find(lines[first].words()) {
        findings.push(finding(PREAMBLE, found.as_str(), first + 1));
    }
    let alone = lines[first + 1..]
        .iter()
        .all(|line| line.kind == Kind::Blank || line.thematic_break);
    if alone && lines[first].heading().is_some() {
        findings.push(finding(HEADING_ONLY, lines[first].words(), first + 1));
    }
    let sections = sections(&lines);
    findings.extend(structure(&lines, &sections));
    findings.extend(deep_bullets(&lines));
    if let Some((value, line)) = text::closing_pleasantry(&lines) {
        findings.push(finding(CLOSER, &value, line));
    }
    let unresolved = sections.iter().filter(|s| s.rank == VERIFICATION).any(|s| {
        let content = s.content(&lines, &sections);
        (s.unresolved_label && has_not_run_items(&content)) || is_unresolved(&content)
    });
    if unresolved && let Some(claim) = success_claim(&lines, first) {
        findings.push(finding(CONFLICT, claim, first + 1));
    }
    findings
}
