//! Preserve the original CLI's published help and required-argument diagnostics.
fn usage(command: &str) -> Option<&'static str> {
    macro_rules! pages {
        ($($name:literal),*) => {
            match command {
                $($name=>Some(include_str!(concat!("../help/",$name,".txt"))),)*
                _=>None,
            }
        }
    }
    pages!(
        "check-adherence",
        "judge",
        "run-evals",
        "run-scenario-eval",
        "run-evals-validate",
        "run-evals-plan",
        "run-evals-score",
        "run-evals-compare",
        "run-evals-measure",
        "run-evals-run",
        "run-scenario-eval-run",
        "run-scenario-eval-validate"
    )
}

pub fn display(name: &str, args: &[String]) -> Option<u8> {
    let top = usage(name)?;
    if args.is_empty() {
        let required = match name {
            "judge" => "--responses, --runner, --output",
            "check-adherence" => "responses",
            _ => "command",
        };
        let header = top.split_once("\n\n")?.0;
        let program = header.strip_prefix("usage: ")?.split_whitespace().next()?;
        eprintln!("{header}\n{program}: error: the following arguments are required: {required}");
        return Some(2);
    }
    if matches!(name, "run-evals" | "run-scenario-eval") && !args[0].starts_with('-') {
        let header = top.split_once("\n\n")?.0;
        let program = header.strip_prefix("usage: ")?.split_whitespace().next()?;
        let choices = header.split_once('{')?.1.split_once('}')?.0;
        if !choices.split(',').any(|v| v == args[0]) {
            let values = choices.replace(',', "', '");
            let value = quoted(&args[0]);
            eprintln!(
                "{header}\n{program}: error: argument command: invalid choice: {value} (choose from '{values}')"
            );
            return Some(2);
        }
    }
    if args.iter().any(|s| matches!(s.as_str(), "-h" | "--help")) {
        let page = usage(&format!("{name}-{}", args[0])).unwrap_or(top);
        print!("{page}");
        return Some(0);
    }
    None
}

// argparse uses Python repr for choices, including non-printing Unicode and separators.
pub fn quoted(value: &str) -> String {
    use std::{fmt::Write, sync::LazyLock};
    static ESCAPE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[\p{C}\p{Z}]").expect("Unicode categories"));
    let quote = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in value.chars() {
        match c {
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            ' ' => out.push(c),
            c if c == quote || c == '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if ESCAPE.is_match(c.encode_utf8(&mut [0; 4])) => {
                let n = c as u32;
                match n {
                    0..=255 => write!(out, "\\x{n:02x}"),
                    256..=65535 => write!(out, "\\u{n:04x}"),
                    _ => write!(out, "\\U{n:08x}"),
                }
                .expect("write to string");
            }
            _ => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Translate Clap's structured diagnostics at the legacy command boundary.
pub fn parse<T: clap::Parser>(name: &str, args: &[String]) -> Result<T, i32> {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    let top = usage(name).expect("parser has a help page");
    let program = top
        .split_whitespace()
        .nth(1)
        .expect("usage includes script name");
    let err =
        match T::try_parse_from(std::iter::once(program).chain(args.iter().map(String::as_str))) {
            Ok(cli) => return Ok(cli),
            Err(e) => e,
        };
    let sub = args.first().and_then(|arg| usage(&format!("{name}-{arg}")));
    let mut page = sub.unwrap_or(top);
    let context = |key| err.get(key).map(|v| v.to_string()).unwrap_or_default();
    let argument = context(ContextKind::InvalidArg);
    let flag = argument.split_whitespace().next().unwrap_or("");
    let value = context(ContextKind::InvalidValue);
    let message = match err.kind() {
        ErrorKind::MissingRequiredArgument => {
            let missing = argument
                .split(", ")
                .filter_map(|v| v.split_whitespace().next())
                .map(|v| v.trim_matches(['<', '>']).to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join(", ");
            format!("the following arguments are required: {missing}")
        }
        ErrorKind::UnknownArgument => {
            page = top;
            format!("unrecognized arguments: {flag}")
        }
        ErrorKind::InvalidValue | ErrorKind::ValueValidation
            if value.is_empty() && args.iter().any(|a| a == flag) =>
        {
            format!("argument {flag}: expected one argument")
        }
        ErrorKind::InvalidValue
            if let Some(ContextValue::Strings(choices)) = err.get(ContextKind::ValidValue) =>
        {
            let values = choices
                .iter()
                .map(|s| quoted(s))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "argument {flag}: invalid choice: {} (choose from {values})",
                quoted(&value)
            )
        }
        ErrorKind::ValueValidation => {
            let kind = if flag == "--budget-usd" {
                "float"
            } else {
                "int"
            };
            format!("argument {flag}: invalid {kind} value: {}", quoted(&value))
        }
        _ => {
            let _ = err.print();
            return Err(err.exit_code());
        }
    };
    let header = page.split_once("\n\n").expect("usage and options").0;
    let command = header[7..].split_once(" [-h]").expect("usage has help").0;
    eprintln!("{header}\n{command}: error: {message}");
    Err(2)
}
