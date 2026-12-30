//! Split a Markdown response into lines whose code and quotations cannot trigger prose rules.
use regex::{Captures, Regex};
use std::sync::LazyLock;

/// Stands in for an inline code span, so that its line is not mistaken for a blank one.
const CODE: char = '\u{fffc}';
/// Stands in for text that the author mentions between quotation marks.
const MENTION: char = '\u{fffd}';

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Blank,
    Prose,
    Quote,
    FenceStart,
    Fenced,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Item {
    Bullet,
    Numbered,
}

impl Item {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Bullet => "bullet",
            Self::Numbered => "numbered",
        }
    }
}

pub(super) struct Line {
    pub(super) kind: Kind,
    pub(super) indent: usize,
    pub(super) item: Option<Item>,
    pub(super) thematic_break: bool,
    /// Prose without indentation, code spans or quoted mentions; empty for every other kind.
    pub(super) text: String,
}

impl Line {
    pub(super) fn heading(&self) -> Option<usize> {
        let level = self.text.bytes().take_while(|&b| b == b'#').count();
        let rest = &self.text[level..];
        ((1..=6).contains(&level) && (rest.is_empty() || rest.starts_with([' ', '\t'])))
            .then_some(level)
    }

    /// Nothing remains to read once code spans are ignored.
    pub(super) fn is_silent(&self) -> bool {
        self.text
            .trim_matches(|c: char| c == CODE || c.is_whitespace())
            .is_empty()
    }

    /// The text from its first word, without heading, list, emphasis or emoji markers.
    pub(super) fn words(&self) -> &str {
        let text = match self.item {
            Some(_) => self.text.split_once([' ', '\t']).map_or("", |(_, s)| s),
            None => &self.text,
        };
        text.trim_start_matches(|c: char| !c.is_alphanumeric() && c != CODE && c != MENTION)
    }

    /// Whether this line can continue the paragraph or list item above it.
    pub(super) fn is_plain(&self) -> bool {
        self.kind == Kind::Prose
            && self.item.is_none()
            && !self.thematic_break
            && self.heading().is_none()
    }
}

fn mask_code(text: &str) -> String {
    let mut output = String::new();
    let mut rest = text;
    while let Some((prefix, marked)) = rest.split_once('`') {
        output.push_str(prefix);
        let ticks = 1 + marked.bytes().take_while(|&b| b == b'`').count();
        rest = &marked[ticks - 1..];
        let mut offset = 0;
        let mut closed = false;
        while let Some(pos) = rest[offset..].find('`') {
            let start = offset + pos;
            let size = rest[start..].bytes().take_while(|&b| b == b'`').count();
            offset = start + size;
            if size == ticks {
                push_mask(&mut output, CODE, &rest[..offset]);
                rest = &rest[offset..];
                closed = true;
                break;
            }
        }
        if !closed {
            output.push_str(&"`".repeat(ticks));
        }
    }
    output.push_str(rest);
    output
}

/// Replace `hidden` with one mask per line so that line numbers stay correct.
fn push_mask(output: &mut String, mask: char, hidden: &str) {
    output.push(mask);
    for _ in hidden.matches('\n') {
        output.push('\n');
        output.push(mask);
    }
}

fn mask_mentions(text: &str) -> String {
    // An opening mark needs a boundary before it, so apostrophes and inch marks do not count.
    static MENTIONS: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        [
            r#"(?P<before>^|[\s(\[{=:*_])(?:"[^"\s][^"\n]*(?:\n[^"\n]*)?"|“[^”]*”)(?P<after>)"#,
            r"(?P<before>^|[\s(\[{=:*_])'[^'\s][^'\n]*'(?P<after>\W|$)",
        ]
        .map(|s| Regex::new(s).expect("fixed quotation expression"))
    });
    MENTIONS.iter().fold(text.to_owned(), |text, re| {
        re.replace_all(&text, |found: &Captures| {
            let mut output = found["before"].to_owned();
            let hidden = &found[0][found["before"].len()..found[0].len() - found["after"].len()];
            push_mask(&mut output, MENTION, hidden);
            output + &found["after"]
        })
        .into_owned()
    })
}

fn join(lines: &[Line]) -> String {
    let lines: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
    lines.join("\n")
}

fn mask_paragraph(lines: &mut [Line]) {
    let masked = mask_mentions(&mask_code(&join(lines)));
    for (line, text) in lines.iter_mut().zip(masked.split('\n')) {
        line.text = text.to_owned();
    }
}

fn opening_fence(body: &str) -> Option<(char, usize)> {
    let marker = body.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let size = body.chars().take_while(|&c| c == marker).count();
    (size >= 3 && (marker == '~' || !body[size..].contains('`'))).then_some((marker, size))
}

pub(super) fn parse(text: &str) -> Vec<Line> {
    static ITEM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?P<bullet>[-*+])|\d+[.)])[ \t]+\S").expect("list marker")
    });
    static BREAK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:[-*_][ \t]*){3,}$").expect("thematic break"));
    let mut lines: Vec<Line> = Vec::new();
    let mut fence = None;
    let mut paragraph = 0;
    let mut quote_open = false;
    // Python splitlines also recognizes stand-alone CR and Unicode separators.
    let normalized = text.replace("\r\n", "\n");
    for raw in normalized.split_terminator([
        '\n', '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}',
        '\u{2029}',
    ]) {
        let body = raw.trim_start_matches([' ', '\t']);
        let mut line = Line {
            kind: Kind::Prose,
            indent: raw[..raw.len() - body.len()]
                .chars()
                .fold(0, |n, c| if c == '\t' { n + 4 - n % 4 } else { n + 1 }),
            item: None,
            thematic_break: false,
            text: String::new(),
        };
        if let Some((marker, size)) = fence {
            let end = body.trim_end_matches([' ', '\t']);
            if end.len() >= size && end.trim_matches(marker).is_empty() {
                fence = None;
            }
            line.kind = Kind::Fenced;
        } else if body.trim().is_empty() {
            line.kind = Kind::Blank;
        } else if let Some(opened) = opening_fence(body) {
            fence = Some(opened);
            line.kind = Kind::FenceStart;
        } else {
            line.thematic_break = BREAK.is_match(body);
            line.item =
                ITEM.captures(body)
                    .filter(|_| !line.thematic_break)
                    .map(|found| match found.name("bullet") {
                        Some(_) => Item::Bullet,
                        None => Item::Numbered,
                    });
            line.text = body.to_owned();
            // A plain line directly below a quoted paragraph still belongs to the quotation.
            if body.starts_with('>') || (quote_open && line.is_plain()) {
                let quoted = body.trim_start_matches(['>', ' ', '\t']);
                quote_open = !quoted.is_empty()
                    && !quoted.starts_with('#')
                    && opening_fence(quoted).is_none();
                line.kind = Kind::Quote;
                line.text.clear();
            }
        }
        if line.kind != Kind::Quote {
            quote_open = false;
        }
        if line.kind != Kind::Prose {
            mask_paragraph(&mut lines[paragraph..]);
            paragraph = lines.len() + 1;
        }
        lines.push(line);
    }
    mask_paragraph(&mut lines[paragraph..]);
    lines
}

/// Consecutive prose lines as one string, each with the index of its first line.
pub(super) fn paragraphs(lines: &[Line]) -> Vec<(usize, String)> {
    let mut output: Vec<(usize, String)> = Vec::new();
    let mut open = false;
    for (i, line) in lines.iter().enumerate() {
        if line.kind != Kind::Prose {
            open = false;
        } else if let Some((_, text)) = output.last_mut().filter(|_| open) {
            text.push('\n');
            text.push_str(&line.text);
        } else {
            output.push((i, line.text.clone()));
            open = true;
        }
    }
    output
}

/// A match as one line, with the one-based response line on which it starts.
pub(super) fn locate(start: usize, text: &str, found: &regex::Match) -> (String, usize) {
    let line = start + text[..found.start()].matches('\n').count() + 1;
    let words: Vec<_> = found.as_str().split_whitespace().collect();
    (words.join(" "), line)
}

/// A pleasantry in the sentence that ends the response, even when that sentence wraps.
pub(super) fn closing_pleasantry(lines: &[Line]) -> Option<(String, usize)> {
    static CLOSER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:let\s+me\s+know\s+if\s+(?:you\s+need\s+anything\s+else|there(?:'s|’s|\s+is)\s+anything\s+else|you\s+have\s+(?:any\s+)?(?:other\s+|more\s+)?questions)|hope\s+(?:this|that)\s+helps\b|happy\s+to\s+clarify\b|feel\s+free\s+to\s+ask\b)").expect("closing pleasantry")
    });
    static SENTENCE_END: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[.!?][)*_]*\s").expect("sentence end"));
    let last = lines.iter().rposition(|line| !line.is_silent())?;
    let mut first = last;
    while first > 0 && lines[first].is_plain() {
        let above = &lines[first - 1];
        if above.is_silent() || above.thematic_break || above.heading().is_some() {
            break;
        }
        first -= 1;
    }
    let text = join(&lines[first..=last]);
    CLOSER
        .find_iter(&text)
        .find(|found| {
            let rest = text[found.end()..].trim_end();
            // A capital starts a new thought, so an earlier pleasantry is not the ending.
            !rest.contains('\n')
                || (!SENTENCE_END.is_match(rest)
                    && rest
                        .split('\n')
                        .skip(1)
                        .all(|line| line.starts_with(char::is_lowercase)))
        })
        .map(|found| locate(first, &text, &found))
}
