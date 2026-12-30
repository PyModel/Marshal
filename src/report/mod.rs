//! Validate and render public reports. Only the producer knows what an agent verified.
mod doc;
mod layout;
mod model;
mod validate;

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, ValueEnum};
use doc::View;
use layout::{Block, Depth, Page};
use model::{Envelope, Event, Kind};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    env,
    fs::File,
    io::{self, BufRead, BufReader, IsTerminal, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

/// A record that never completes must not hold the rest of a stream in memory.
const RECORD_LIMIT: usize = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    /// Wrapped terminal text.
    Text,
    /// Markdown for a host that renders it.
    Markdown,
}

/// The default width of wrapped prose, in display columns.
const PROSE: u16 = 88;

#[derive(Parser)]
#[command(
    name = "marshal report",
    about = "Validate and render a public agent report from JSON. Read standard input by default.",
    after_help = "Exit status: 0 for an accepted report, 1 when a record was rejected and a readable fallback was shown, 2 for a usage error."
)]
struct Options {
    /// Print the shared reporting instructions and the JSON contract.
    #[arg(long, conflicts_with_all = ["details", "plain", "stream", "width", "export", "schema", "check"])]
    instructions: bool,
    /// Print the JSON Schema of a version 1 report.
    #[arg(long, conflicts_with_all = ["details", "plain", "stream", "width", "export", "check"])]
    schema: bool,
    /// Validate only. Print the findings instead of the report.
    #[arg(long, conflicts_with_all = ["stream", "export"])]
    check: bool,
    /// JSON file, or - for stdin.
    #[arg(default_value = "-")]
    file: PathBuf,
    /// Verbose view: include exact artifact targets, notes and routine activity.
    #[arg(long, visible_alias = "verbose")]
    details: bool,
    /// Disable terminal decoration and cursor control.
    #[arg(long)]
    plain: bool,
    /// Read successive records, with replaceable progress on an interactive terminal.
    #[arg(long)]
    stream: bool,
    /// Output format.
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
    /// Override the terminal width in columns.
    #[arg(long, value_parser = clap::value_parser!(u16).range(12..))]
    width: Option<u16>,
    /// Export the accepted public records as JSON Lines. The file must be new.
    #[arg(long)]
    export: Option<PathBuf>,
}

/// Write the export beside its destination and publish it only when the run completes.
struct Export {
    file: NamedTempFile,
    path: PathBuf,
    records: usize,
}

impl Export {
    fn create(path: &Path) -> Result<Self> {
        // Refuse to replace an input, an existing log or a symlink.
        ensure!(
            path.symlink_metadata().is_err(),
            "export file already exists: {}",
            path.display()
        );
        let parent = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        Ok(Self {
            file: NamedTempFile::new_in(parent)
                .with_context(|| format!("cannot write an export in {}", parent.display()))?,
            path: path.to_owned(),
            records: 0,
        })
    }
    fn record(&mut self, value: &Value) -> Result<()> {
        serde_json::to_writer(&mut self.file, value)?;
        writeln!(self.file)?;
        self.records += 1;
        Ok(())
    }
    fn publish(mut self) -> Result<()> {
        if self.records == 0 {
            return Ok(());
        }
        self.file.flush()?;
        self.file
            .persist_noclobber(&self.path)
            .with_context(|| format!("cannot create export {}", self.path.display()))?;
        Ok(())
    }
}

struct Stream<'a, W: Write> {
    page: &'a Page,
    view: View,
    out: &'a mut W,
    export: Option<Export>,
    transient: bool,
    accepted: usize,
    rejected: usize,
    routine: usize,
    repeated: usize,
    last_seq: HashMap<String, u64>,
    finished: HashSet<String>,
    last_report: String,
}

/// Whether the text read so far still has an open bracket or string.
#[derive(Default)]
struct Balance {
    depth: usize,
    string: bool,
    escape: bool,
}

impl Balance {
    fn feed(&mut self, line: &str) {
        for byte in line.bytes() {
            if self.string {
                if self.escape {
                    self.escape = false;
                } else if byte == b'\\' {
                    self.escape = true;
                } else if byte == b'"' {
                    self.string = false;
                }
            } else {
                match byte {
                    b'"' => self.string = true,
                    b'{' | b'[' => self.depth += 1,
                    b'}' | b']' => self.depth = self.depth.saturating_sub(1),
                    _ => {}
                }
            }
        }
    }

    fn open(&self) -> bool {
        self.depth > 0 || self.string
    }
}

impl<W: Write> Stream<'_, W> {
    fn settle(&mut self) -> Result<()> {
        if self.transient {
            write!(self.out, "\r\x1b[2K")?;
            self.transient = false;
        }
        Ok(())
    }
    fn show(&mut self, blocks: &[Block]) -> Result<()> {
        self.settle()?;
        write!(self.out, "{}", self.page.render(blocks))?;
        self.out.flush()?;
        Ok(())
    }
    fn reject(&mut self, reason: String, record: Option<&Value>) -> Result<()> {
        self.rejected += 1;
        // A report keeps its surviving request and summary. A stray line shows only a notice.
        let blocks = match record {
            Some(value)
                if value
                    .get("schema_version")
                    .or(value.get("headline"))
                    .is_some() =>
            {
                doc::incomplete(&[reason], record)
            }
            _ => vec![doc::notice(format!("{reason} The record was skipped."))],
        };
        self.show(&blocks)
    }
    fn accept(&mut self, value: Value) -> Result<()> {
        let Envelope { event, run_id, seq } = match model::parse(value.clone()) {
            Ok(envelope) => envelope,
            Err(error) => return self.reject(format!("{error:#}."), Some(&value)),
        };
        // A late or repeated event must not replace a newer state of the same run.
        if let Some(seq) = seq {
            if self.last_seq.get(&run_id).is_some_and(|last| seq <= *last) {
                self.repeated += 1;
                return Ok(());
            }
            self.last_seq.insert(run_id.clone(), seq);
        }
        let finished = !run_id.is_empty() && self.finished.contains(&run_id);
        match event {
            Event::Report(report) => {
                let findings = validate::check(&report);
                if !findings.invalid.is_empty() {
                    self.rejected += 1;
                    let reasons: Vec<String> = findings
                        .invalid
                        .iter()
                        .map(|reason| format!("{reason}."))
                        .collect();
                    return self.show(&doc::incomplete(&reasons, Some(&value)));
                }
                if finished && report.kind == Kind::Progress {
                    self.repeated += 1;
                    return Ok(());
                }
                let text = self
                    .page
                    .render(&doc::report(&report, &findings, &self.view));
                if text == self.last_report {
                    self.repeated += 1;
                    return Ok(());
                }
                if report.kind == Kind::Final && !run_id.is_empty() {
                    self.finished.insert(run_id);
                }
                self.settle()?;
                write!(self.out, "{text}")?;
                self.last_report = text;
            }
            Event::Progress(_) | Event::Activity(_) if finished => {
                self.repeated += 1;
                return Ok(());
            }
            Event::Progress(text) if self.page.terminal => {
                self.settle()?;
                write!(self.out, "{}", self.page.progress(&text))?;
                self.transient = true;
            }
            Event::Progress(text) => {
                writeln!(self.out, "Progress: {}", self.page.progress(&text))?;
            }
            Event::Activity(_) if !self.view.details => self.routine += 1,
            Event::Activity(text) => {
                self.settle()?;
                writeln!(self.out, "Activity: {}", layout::clean(&text))?;
            }
            Event::Failure(item) => {
                self.settle()?;
                write!(self.out, "{}", self.page.render(&[doc::failure(&item)]))?;
            }
        }
        self.accepted += 1;
        if let Some(export) = &mut self.export {
            export.record(&value)?;
        }
        self.out.flush()?;
        Ok(())
    }

    fn run(mut self, input: impl BufRead) -> Result<i32> {
        let mut buffer = String::new();
        let mut start = 0;
        // The lines of the open record, so that the lines after a bad one can be read again.
        let mut held: Vec<(usize, String)> = Vec::new();
        let mut replay: VecDeque<(usize, String)> = VecDeque::new();
        let mut balance = Balance::default();
        let mut parse_at = 0;
        let mut lines = input.lines().enumerate();
        loop {
            let next = match replay.pop_front() {
                Some(line) => Some(line),
                None => match lines.next() {
                    Some((index, line)) => {
                        Some((index, line.context("cannot read the report stream")?))
                    }
                    None => None,
                },
            };
            let last = next.is_none();
            if let Some((index, line)) = next {
                let line = match line.strip_prefix('\u{feff}') {
                    Some(rest) => rest.to_owned(),
                    None => line,
                };
                if buffer.is_empty() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    start = index + 1;
                }
                buffer.push_str(&line);
                buffer.push('\n');
                balance.feed(&line);
                held.push((index, line));
            } else if buffer.trim().is_empty() {
                break;
            }
            let open = buffer.trim_start().starts_with(['{', '[']) && buffer.len() < RECORD_LIMIT;
            // A record with an open bracket or string cannot be complete, so parsing it again
            // on every line would cost quadratic time. It is parsed when it closes, when it
            // doubles in size, at the record limit and at the end of the input.
            if !last && open && balance.open() && buffer.len() < parse_at {
                continue;
            }
            // One bad line must not hide the records that follow it.
            let mut values = Vec::new();
            let mut failure = None;
            for value in serde_json::Deserializer::from_str(&buffer).into_iter::<Value>() {
                match value {
                    Ok(value) => values.push(value),
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
            }
            match failure {
                Some(error) if error.is_eof() && open => {
                    if last {
                        break;
                    }
                    parse_at = (buffer.len() * 2).max(4096);
                    continue;
                }
                Some(error) => {
                    for value in values {
                        self.accept(value)?;
                    }
                    self.reject(format!("Line {start} is not valid JSON ({error})."), None)?;
                    // The record ends at the line of a syntax error. Later lines start anew.
                    if !error.is_eof() {
                        // An error at column 0 belongs to the line break of the line before.
                        let line = error
                            .line()
                            .saturating_sub(usize::from(error.column() == 0));
                        let bad = line.clamp(1, held.len());
                        for line in held.drain(bad..).rev() {
                            replay.push_front(line);
                        }
                    }
                }
                None => {
                    for value in values {
                        self.accept(value)?;
                    }
                }
            }
            buffer.clear();
            held.clear();
            balance = Balance::default();
            parse_at = 0;
        }
        if !buffer.trim().is_empty() {
            self.rejected += 1;
            let reason = format!(
                "The stream ended inside the record that starts at line {start}. Nothing after it was received."
            );
            self.show(&doc::incomplete(&[reason], None))?;
        }
        self.settle()?;
        let mut summary = Vec::new();
        if self.routine > 0 {
            summary.push(doc::activity_count(self.routine));
        }
        if self.repeated > 0 {
            summary.push(Block::Line(vec![layout::span(
                format!(
                    "Ignored {} repeated or out-of-order record(s).",
                    self.repeated
                ),
                layout::Style::Muted,
            )]));
        }
        if !summary.is_empty() {
            let text = self.page.render(&summary);
            write!(self.out, "{text}")?;
        }
        self.out.flush()?;
        if let Some(export) = self.export.take() {
            export.publish()?;
        }
        ensure!(
            self.accepted + self.rejected > 0,
            "expected a report on stdin"
        );
        Ok(i32::from(self.rejected > 0))
    }
}

/// Render one report. A rejected record still gives the reader a readable, honest text.
fn single(text: &str, opts: &Options, page: &Page, out: &mut impl Write) -> Result<i32> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    ensure!(!text.trim().is_empty(), "expected a report on stdin");
    let view = View {
        details: opts.details,
        width: page.width,
    };
    let structured = text.trim_start().starts_with(['{', '[']);
    let (blocks, findings, value) = match serde_json::from_str::<Value>(text) {
        // Prose is a complete reply. A broken payload is not, and it is never dumped.
        Err(_) if !structured => {
            let blocks = doc::prose("The input is not a Marshal report.", text);
            (blocks, vec!["the input is not JSON".to_owned()], None)
        }
        Err(error) => {
            let reason = format!("The input is not valid JSON ({error}). Use --stream for events.");
            (
                doc::incomplete(std::slice::from_ref(&reason), None),
                vec![reason],
                None,
            )
        }
        Ok(value) => match model::parse(value.clone()) {
            Ok(Envelope {
                event: Event::Report(report),
                ..
            }) => {
                let findings = validate::check(&report);
                if findings.invalid.is_empty() {
                    let blocks = doc::report(&report, &findings, &view);
                    (blocks, findings.conflicts, Some(value))
                } else {
                    let reasons: Vec<String> =
                        findings.invalid.iter().map(|r| format!("{r}.")).collect();
                    (doc::incomplete(&reasons, Some(&value)), reasons, None)
                }
            }
            Ok(_) => {
                let reason = "Expected one report. Use --stream for events.".to_owned();
                (
                    doc::incomplete(std::slice::from_ref(&reason), None),
                    vec![reason],
                    None,
                )
            }
            Err(error) => {
                let reason = format!("{error:#}.");
                (
                    doc::incomplete(std::slice::from_ref(&reason), Some(&value)),
                    vec![reason],
                    None,
                )
            }
        },
    };
    if opts.check {
        match (&value, findings.is_empty()) {
            (Some(_), true) => writeln!(out, "valid")?,
            (Some(_), false) => writeln!(
                out,
                "valid, with a conflict between the outcome and its checks:"
            )?,
            (None, _) => writeln!(out, "invalid:")?,
        }
        for finding in &findings {
            writeln!(out, "- {}", layout::clean(finding))?;
        }
        return Ok(i32::from(value.is_none()));
    }
    if let (Some(path), Some(value)) = (&opts.export, &value) {
        let mut export = Export::create(path)?;
        export.record(value)?;
        export.publish()?;
    }
    write!(out, "{}", page.render(&blocks))?;
    Ok(i32::from(value.is_none()))
}

pub fn run(args: &[String]) -> Result<i32> {
    let opts = Options::parse_from(
        std::iter::once("marshal report").chain(args.iter().map(String::as_str)),
    );
    let mut out = io::stdout().lock();
    if opts.instructions {
        write!(
            out,
            "{}",
            include_str!("../../skills/marshal-report/SKILL.md")
        )?;
        return Ok(0);
    }
    if opts.schema {
        write!(
            out,
            "{}",
            include_str!("../../schemas/marshal-report.v1.schema.json")
        )?;
        return Ok(0);
    }
    let markdown = opts.format == Format::Markdown;
    let terminal = io::stdout().is_terminal()
        && !opts.plain
        && !markdown
        && env::var_os("TERM").is_none_or(|v| v != "dumb");
    let color = if !terminal || env::var_os("NO_COLOR").is_some_and(|s| !s.is_empty()) {
        Depth::None
    } else if matches!(env::var("COLORTERM").as_deref(), Ok("truecolor" | "24bit")) {
        Depth::True
    } else {
        Depth::Ansi256
    };
    // Long lines are hard to read: without an explicit width, prose stops at 88 columns.
    let columns = opts.width.unwrap_or_else(|| {
        terminal_size::terminal_size_of(io::stdout()).map_or(PROSE, |(w, _)| w.0.min(PROSE))
    });
    let page = Page {
        width: usize::from(columns).clamp(12, 120),
        terminal,
        links: terminal
            && (env::var_os("WT_SESSION").is_some()
                || matches!(
                    env::var("TERM_PROGRAM").as_deref(),
                    Ok("iTerm.app" | "WezTerm" | "vscode" | "ghostty")
                )),
        color,
        markdown,
    };
    let mut input: Box<dyn BufRead> = if opts.file.as_os_str() == "-" {
        Box::new(io::stdin().lock())
    } else {
        Box::new(BufReader::new(File::open(&opts.file).with_context(
            || format!("cannot open {}", opts.file.display()),
        )?))
    };
    if opts.stream {
        let stream = Stream {
            page: &page,
            view: View {
                details: opts.details,
                width: page.width,
            },
            out: &mut out,
            export: opts.export.as_deref().map(Export::create).transpose()?,
            transient: false,
            accepted: 0,
            rejected: 0,
            routine: 0,
            repeated: 0,
            last_seq: HashMap::new(),
            finished: HashSet::new(),
            last_report: String::new(),
        };
        return stream.run(input);
    }
    let mut text = String::new();
    if let Err(error) = input.read_to_string(&mut text) {
        bail!("cannot read the report: {error}");
    }
    single(&text, &opts, &page, &mut out)
}
