#![forbid(unsafe_code)]
mod adherence;
mod codex;
mod evals;
mod help;
mod install;
mod judge;
mod package;
mod pi;
mod report;
use std::{env, process::ExitCode};

mod assets;
use assets::root;

fn json_line(value: &serde_json::Value) -> String {
    use serde::Serialize;
    struct Spaced;
    impl serde_json::ser::Formatter for Spaced {
        fn begin_array_value<W: std::io::Write + ?Sized>(
            &mut self,
            w: &mut W,
            first: bool,
        ) -> std::io::Result<()> {
            if first { Ok(()) } else { w.write_all(b", ") }
        }
        fn begin_object_key<W: std::io::Write + ?Sized>(
            &mut self,
            w: &mut W,
            first: bool,
        ) -> std::io::Result<()> {
            self.begin_array_value(w, first)
        }
        fn begin_object_value<W: std::io::Write + ?Sized>(
            &mut self,
            w: &mut W,
        ) -> std::io::Result<()> {
            w.write_all(b": ")
        }
    }
    let mut bytes = Vec::new();
    value
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut bytes, Spaced,
        ))
        .expect("JSON values serialize into memory");
    String::from_utf8(bytes).expect("JSON encoder emits UTF-8")
}

const BRAND: &str = "Marshal — Agent output. In order.";

fn main() -> ExitCode {
    // A reader that closes the pipe early, such as head, is not a failure of this command.
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or_default();
        if message.starts_with("failed printing to std") && message.contains("Broken pipe") {
            assets::cleanup();
            std::process::exit(0);
        }
        default(info);
    }));
    let code = run();
    assets::cleanup();
    code
}

fn run() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let usage = "Usage: marshal <command> [OPTIONS]\n\nCommands:\n  setup             Enable default reports and daily updates\n  report            Format agent updates from JSON\n  package-qoder-plugin\n  manage-install\n  check-codex-plugin\n  check-pi-extension\n  run-evals\n  run-scenario-eval\n  judge\n  check-adherence";
    let Some((name, args)) = args.split_first() else {
        eprintln!("{BRAND}\n\n{usage}");
        return ExitCode::from(2);
    };
    if let Some(code) = help::display(name, args) {
        return ExitCode::from(code);
    }
    let result = match name.as_str() {
        "package-qoder-plugin" => package::run(args),
        "setup" => install::setup::run(args),
        "report" => report::run(args),
        "manage-install" => install::run(args),
        "judge" => judge::run(args),
        "check-adherence" => adherence::run(args),
        "check-pi-extension" => pi::run(args).map_err(probe_error),
        "check-codex-plugin" => codex::run(args).map_err(probe_error),
        "run-evals" => evals::run(args),
        "run-scenario-eval" => evals::scenario::run(args),
        "-h" | "--help" => {
            println!("{BRAND}\n\n{usage}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("marshal: unknown command '{name}'\n{usage}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(err)
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err:#}");
            ExitCode::FAILURE
        }
    }
}

/// A host probe must not pass on a broken pipe to the host: keep the message, drop the kind
/// that the output handling above treats as a closed reader.
fn probe_error(error: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!("{error:#}")
}
