//! One document shape, two emitters: terminal text and Markdown.
use std::fmt::Write;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Good,
    Active,
    Warn,
    Bad,
    Neutral,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Style {
    Title,
    Muted,
    Status(Tone),
    Badge(Tone),
    Text,
}

pub(super) struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

pub(super) fn span(text: impl Into<String>, style: Style) -> Span {
    Span {
        text: text.into(),
        style,
        link: None,
    }
}

pub(super) enum Block {
    /// The first line: an optional status label, then the outcome.
    Head(Vec<Span>),
    Heading(String),
    /// A bullet with its supporting text. The text may hold several lines.
    Bullet(Vec<Span>, Vec<(String, Style)>),
    Line(Vec<Span>),
    /// Free text below a heading.
    Body(String),
    /// An exact value that must stay copyable, so it is never wrapped or shortened.
    Exact(String),
    Rule,
    Blank,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Depth {
    None,
    Ansi256,
    True,
}

pub(super) struct Page {
    pub width: usize,
    pub terminal: bool,
    pub links: bool,
    pub color: Depth,
    pub markdown: bool,
}

/// Show untrusted text as text: no terminal controls and no direction overrides.
pub(super) fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{061c}')
            {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// Tone for a free-text label from the first report format.
pub(super) fn label_tone(status: &str) -> Tone {
    match status.trim().to_lowercase().as_str() {
        "passed" | "verified" | "complete" | "succeeded" => Tone::Good,
        "failed" | "failure" | "unexpected failure" => Tone::Bad,
        "in review" | "retry started" | "running" | "rerunning" | "in progress" => Tone::Active,
        "needs attention" | "unexpected pass" | "blocked" | "open to veto" | "pending"
        | "not run" | "partial" | "waiting" | "cancelled" | "unknown" => Tone::Warn,
        _ => Tone::Neutral,
    }
}

fn codes(tone: Tone) -> (&'static str, u8) {
    match tone {
        Tone::Good => ("63;215;154", 78),
        Tone::Active => ("129;178;255", 111),
        Tone::Warn => ("242;196;111", 221),
        Tone::Bad => ("255;142;142", 210),
        Tone::Neutral => ("154;164;178", 247),
    }
}

fn paint(depth: Depth, style: Style) -> Option<String> {
    if depth == Depth::None {
        return None;
    }
    let color = |tone, ground: u8| match depth {
        Depth::True => format!("{ground}8;2;{}", codes(tone).0),
        _ => format!("{ground}8;5;{}", codes(tone).1),
    };
    Some(match style {
        Style::Text => return None,
        Style::Title => "\x1b[1m".into(),
        Style::Muted => format!("\x1b[{}m", color(Tone::Neutral, 3)),
        Style::Status(tone) => format!("\x1b[1;{}m", color(tone, 3)),
        Style::Badge(tone) => {
            let ink = if depth == Depth::True {
                "38;2;17;19;24"
            } else {
                "38;5;16"
            };
            format!("\x1b[1;{ink};{}m", color(tone, 4))
        }
    })
}

struct Wrap<'a> {
    page: &'a Page,
    out: String,
    used: usize,
    indent: usize,
    /// No word is on the current line yet.
    fresh: bool,
    run: String,
    style: Style,
    link: Option<&'a str>,
}

impl<'a> Wrap<'a> {
    fn new(page: &'a Page, first: &str, indent: usize) -> Self {
        Self {
            page,
            out: first.into(),
            used: first.width(),
            indent,
            fresh: true,
            run: String::new(),
            style: Style::Text,
            link: None,
        }
    }
    /// Emit the pending text of one span on one line as a single styled run.
    fn flush(&mut self) {
        if self.run.is_empty() {
            return;
        }
        if let Some(target) = self.link {
            write!(self.out, "\x1b]8;;{target}\x1b\\").expect("write to String");
        }
        match paint(self.page.color, self.style) {
            Some(code) => {
                self.out.push_str(&code);
                self.out.push_str(&self.run);
                self.out.push_str("\x1b[0m");
            }
            None => self.out.push_str(&self.run),
        }
        if self.link.is_some() {
            self.out.push_str("\x1b]8;;\x1b\\");
        }
        self.run.clear();
    }
    fn newline(&mut self) {
        self.flush();
        self.out.push('\n');
        self.out.push_str(&" ".repeat(self.indent));
        self.used = self.indent;
        self.fresh = true;
    }
    fn append(&mut self, item: &'a Span) {
        let value = clean(&item.text);
        let mut first = true;
        for word in value.split_whitespace() {
            if !self.fresh && self.used + 1 + word.width() > self.page.width {
                self.newline();
            }
            if !self.fresh {
                // The gap before a span stays unstyled; gaps inside a span join its run.
                if first {
                    self.out.push(' ');
                } else {
                    self.run.push(' ');
                }
                self.used += 1;
            }
            if first {
                self.style = item.style;
                self.link = if self.page.links {
                    item.link.as_deref()
                } else {
                    None
                };
                first = false;
            }
            for grapheme in word.graphemes(true) {
                if !self.fresh && self.used + grapheme.width() > self.page.width {
                    self.newline();
                }
                self.used += grapheme.width();
                self.run.push_str(grapheme);
                self.fresh = false;
            }
        }
        self.flush();
        self.link = None;
    }
    fn finish(mut self) -> String {
        self.flush();
        self.out
    }
}

impl Page {
    fn wrapped(&self, first: &str, indent: usize, spans: &[Span]) -> String {
        let mut wrap = Wrap::new(self, first, indent);
        for item in spans {
            wrap.append(item);
        }
        wrap.finish()
    }

    /// Keep paragraphs, one level of nested bullets and code lines from multi-line text.
    fn body(&self, indent: usize, text: &str, style: Style, lines: &mut Vec<String>) {
        let pad = " ".repeat(indent);
        let mut fenced = false;
        for raw in text.lines() {
            let line = raw.trim_end();
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") {
                fenced = !fenced;
                if self.markdown {
                    lines.push(format!("{pad}{}", clean(trimmed)));
                }
                continue;
            }
            if fenced {
                lines.push(format!("{pad}{}", clean(line)));
                continue;
            }
            if trimmed.is_empty() {
                continue;
            }
            let nested = ["- ", "* ", "• "]
                .iter()
                .find_map(|mark| trimmed.strip_prefix(mark));
            let (first, hang, content) = match nested {
                Some(rest) => (format!("{pad}- "), indent + 2, rest),
                None => (pad.clone(), indent, trimmed),
            };
            if self.markdown {
                lines.push(format!("{first}{}", clean(content)));
            } else {
                lines.push(self.wrapped(&first, hang, &[span(content, style)]));
            }
        }
    }

    fn inline(spans: &[Span]) -> String {
        let mut out = String::new();
        for item in spans {
            let text = clean(&item.text);
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push(' ');
            }
            match item.style {
                Style::Title | Style::Status(_) | Style::Badge(_) => {
                    write!(out, "**{text}**").expect("write to String")
                }
                Style::Muted | Style::Text => out.push_str(&text),
            }
        }
        out
    }

    pub(super) fn render(&self, blocks: &[Block]) -> String {
        let mut lines = Vec::new();
        let bullet = if self.terminal && !self.markdown {
            "• "
        } else {
            "- "
        };
        for block in blocks {
            match block {
                Block::Blank => lines.push(String::new()),
                Block::Rule if self.markdown => {}
                Block::Rule => lines.push(
                    if self.terminal { "─" } else { "-" }
                        .repeat(self.width.saturating_sub(1).min(40)),
                ),
                Block::Exact(value) if self.markdown => lines.push(format!("  `{value}`")),
                Block::Exact(value) => lines.push(format!("  {value}")),
                Block::Heading(title) if self.markdown => lines.push(format!("## {title}")),
                Block::Heading(title) => {
                    lines.push(self.wrapped("", 0, &[span(title.as_str(), Style::Title)]))
                }
                Block::Head(spans) | Block::Line(spans) if self.markdown => {
                    lines.push(Self::inline(spans))
                }
                Block::Head(spans) | Block::Line(spans) => lines.push(self.wrapped("", 0, spans)),
                Block::Body(text) => self.body(0, text, Style::Text, &mut lines),
                Block::Bullet(spans, body) => {
                    if self.markdown {
                        lines.push(format!("- {}", Self::inline(spans)));
                    } else {
                        lines.push(self.wrapped(bullet, 2, spans));
                    }
                    for (text, style) in body {
                        self.body(2, text, *style, &mut lines);
                    }
                }
            }
        }
        lines.push(String::new());
        lines.join("\n")
    }

    /// One replaceable line. Mark a shortened message, so that it is not read as complete.
    pub(super) fn progress(&self, message: &str) -> String {
        let text = clean(message);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.width() < self.width {
            return text;
        }
        let mut shown = String::new();
        for grapheme in text.graphemes(true) {
            if shown.width() + grapheme.width() + 1 >= self.width {
                break;
            }
            shown.push_str(grapheme);
        }
        shown.push('…');
        shown
    }
}
