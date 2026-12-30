//! Deterministic formatting rules of the ADHD-mode skill.
use super::{
    Rule, finding,
    text::{self, Item, Kind, Line},
};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

const OPENER: Rule = ("no_forbidden_opener", "opener");
const CLOSER: Rule = ("no_forbidden_closer", "closer");
const RECAP: Rule = ("no_forbidden_recap", "recap");
const TONE: Rule = ("no_emotional_error_filler", "tone");
const TANGENT: Rule = ("no_tangent_sidebar", "tangent");
const IDIOM: Rule = ("no_figurative_idiom", "idiom");
const LIST_CAP: Rule = ("list_cap_five", "list-cap");
const EMPTY: Rule = ("no_empty_response", "empty");
pub(super) const RULES: &[Rule] = &[OPENER, CLOSER, RECAP, TONE, TANGENT, IDIOM, LIST_CAP, EMPTY];

struct List {
    indent: usize,
    kind: Item,
    count: usize,
    start: usize,
}

impl List {
    fn finding(&self) -> Option<Value> {
        (self.count > 5).then(|| {
            let value = format!("{} list ({} items, cap 5)", self.kind.name(), self.count);
            finding(LIST_CAP, &value, self.start)
        })
    }
}

/// A line such as `Second group:` or `**Second group**` separates two lists.
fn is_group_label(line: &Line) -> bool {
    let text = line.text.trim_end();
    text.trim_end_matches(['*', '_']).ends_with(':')
        || (text.len() > 4 && text.starts_with("**") && text.ends_with("**"))
}

fn long_lists(lines: &[Line]) -> Vec<Value> {
    let mut lists: Vec<List> = Vec::new();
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
        // Markdown keeps a wrapped line in its item whatever its indentation.
        if paragraph_open && line.is_plain() && !is_group_label(line) {
            continue;
        }
        paragraph_open = line.item.is_some() || line.is_plain();
        while lists.last().is_some_and(|l| {
            line.thematic_break
                || l.indent > line.indent
                || (l.indent == line.indent && Some(l.kind) != line.item)
        }) {
            findings.extend(lists.pop().and_then(|l| l.finding()));
        }
        if let Some(kind) = line.item {
            if let Some(current) = lists.last_mut().filter(|l| l.indent == line.indent) {
                current.count += 1;
            } else {
                lists.push(List {
                    indent: line.indent,
                    kind,
                    count: 1,
                    start: i + 1,
                });
            }
        }
    }
    findings.extend(lists.iter().filter_map(List::finding));
    findings
}

pub(super) fn check(response: &str, long: bool) -> Vec<Value> {
    // Code spans before the opener are ignored; list markers are not.
    static OPENERS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^[\s\x{fffc}]*(?:#{1,6}\s+)?[\s*_]*(?P<opener>great\s+question\b|let\s+me\b|i['’]ll\b|sure[*_]*(?:\s*[!,.:;—–]|\s+-\s|\s*$)|looking\s+at\s+your\b|to\s+answer\s+your\s+question\b)").expect("opener expression")
    });
    static PHRASES: LazyLock<[(Rule, Regex); 4]> = LazyLock::new(|| {
        [
            (RECAP, r"\b(?:i['’]ve|i\s+have)\s+now\s+done\b"),
            (
                TONE,
                r"\b(?:uh[-\s]oh|oh\s+no|there\s+seems\s+to\s+be\s+(?:a\s+problem|an\s+issue))\b",
            ),
            (TANGENT, r"\bby\s+the\s+way\b"),
            (
                IDIOM,
                r"\b(?:circle\s+back|get\s+the\s+ball\s+rolling|on\s+the\s+same\s+page)\b",
            ),
        ]
        .map(|(rule, s)| {
            let re = Regex::new(&format!("(?i){s}")).expect("fixed adherence expression");
            (rule, re)
        })
    });
    // "On the same page of the PDF" is a location, not an idiom.
    static LOCATION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^\s+of\b").expect("page location"));
    if response.trim().is_empty() {
        return vec![finding(EMPTY, "empty response", 1)];
    }
    let lines = text::parse(response);
    let mut findings = if long { Vec::new() } else { long_lists(&lines) };
    if let Some(i) = lines.iter().position(|line| !line.is_silent())
        && let Some(found) = OPENERS.captures(&lines[i].text)
    {
        findings.push(finding(OPENER, &found["opener"], i + 1));
    }
    if let Some((value, line)) = text::closing_pleasantry(&lines) {
        findings.push(finding(CLOSER, &value, line));
    }
    for (start, paragraph) in text::paragraphs(&lines) {
        for (rule, re) in PHRASES.iter() {
            for found in re.find_iter(&paragraph) {
                let (value, line) = text::locate(start, &paragraph, &found);
                if value.to_lowercase().ends_with("same page")
                    && LOCATION.is_match(&paragraph[found.end()..])
                {
                    continue;
                }
                findings.push(finding(*rule, &value, line));
            }
        }
    }
    findings
}
