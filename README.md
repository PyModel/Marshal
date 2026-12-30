<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/logos/marshal-logo-reverse.svg">
  <img alt="Marshal" width="320" src="docs/brand/logos/marshal-logo-color.svg">
</picture>

**Agent output. In order.**

Marshal helps coding agents present their work in organized reports.

## Install for all six CLIs

Run this line from a checkout with Rust 1.101 or later, curl and Cargo on PATH.

```sh
cargo install --path . --locked && marshal setup
```

For the latest published version, use Git and the same prerequisites.

```sh
cargo install --git https://github.com/PyModel/Marshal.git --branch main --locked && marshal setup
```

Restart your agent. Marshal enables compact status reports in AGY, Codex, Claude Code, Pi,
OMP and OpenCode. It installs a daily rule refresh through launchd on macOS or a systemd
user timer on Linux. AGY also needs Node.js for its session hook.

## Reply modes

Marshal has two reply modes. Setup shows them on the first installation and asks which one
to use. Press Enter, or run it without a terminal, to keep concise.

| Mode | Reply | Turn it on |
| --- | --- | --- |
| Concise (default) | The smallest reply that answers: one outcome sentence and three to five bullets for a question, a short report for a finished task. | `marshal setup --mode concise`, or say "concise mode" in a session. |
| Verbose | An overview of about 100 to 180 words, then the complete detail: findings, architecture, workflow, a verification table and a reference section. | `marshal setup --mode verbose`, or say "verbose mode" in a session. |

- `marshal setup --mode` changes the default of every new session. Setup without the option
  and the daily refresh keep the mode that you chose. On an existing installation it changes
  only the mode: daily updates stay on or off as they were.
- The Claude Code plugin's output style is always concise. Say "verbose mode" in a session
  there, or use `marshal setup --mode verbose`, which writes the user instructions.
- A phrase in a session changes that session only.
- One request can ask for the other mode: "in detail", "complete" or "tell me all about" gets
  a verbose reply, and "brief" or "summary" gets a concise one.
- The output device never changes the mode. A pipe, a capture or a missing terminal gets the
  same reply as the terminal.
- A concise session loads only the short rules, about 10,000 characters. The verbose layout
  and the JSON contract sit below the `## On-demand rules` heading of the skill: the agent
  reads them through the installed `marshal-report` skill when a reply needs them. That copy
  follows the daily refresh. `marshal report --instructions` prints the copy built into the
  binary, as a fallback. A verbose default loads everything in every session.
- The prompt cannot block an installation. It accepts three answers, and it keeps concise
  after a closed input. Pass `--mode` in a script that runs setup in a terminal.
- The rules also give exact reply templates, a list of things never to write, the wording
  for an empty, failed, partial or stale result, and a limit of two retries for a failure
  that can pass on its own.

Use `marshal setup --preview` to inspect the changes, `marshal setup --offline` for
bundled instructions only, and `marshal setup --uninstall` to remove the integration.
See [installation and update details](INSTALL.md) for file locations and conflicts.

In AGY, the rules are on by default after `marshal setup`: a session hook adds them to every
new session as a system message. Turn them off with `agy plugin disable marshal`.
See [AGY activation](INSTALL.md#agy-activation) for the flag file and the other controls.

## Build the CLI

Run `cargo build --release --locked` from the checkout. Run `target/release/marshal --help` to list commands.
Copy the executable to a directory on your PATH. It embeds the plugin and evaluation assets from [plugins/marshal/](plugins/marshal/).
In the workspace, builds under `target/` read those assets from the checkout. Set `MARSHAL_ROOT` to use an explicit plugin root.
A standalone build writes packages under the current directory by default. Host probes still require the host executable.

## Contribute

Read [the contribution guide](CONTRIBUTING.md) for local tests and host smoke checks.
See [security reporting](SECURITY.md) and the [MIT license](LICENSE).

## Brand kit

Use the [color mark](docs/brand/marks/marshal-mark-color.svg) on light surfaces and the
[reverse mark](docs/brand/marks/marshal-mark-reverse.svg) on dark surfaces.
See the [brand guide](docs/brand/guide/Marshal-Brand-Guide.pdf) and [palette](docs/brand/integration/marshal-tokens.css).

## Render an agent update

For skill-aware agents, copy [marshal-report](skills/marshal-report/SKILL.md) into the host's project skill directory as `marshal-report/SKILL.md`.
For agents that accept Markdown instructions, use `marshal report --instructions` to print the same template.
For a terminal integration, send public events to `marshal report --stream`. Use `progress` for replaceable text, `activity` for routine events, and `failure` for an error with its effect and next action. Pass the agent's public JSON to the executable through stdin or a file.

```sh
cargo run --quiet -- report examples/stopped-orders.json --width 80
cargo run --quiet -- report examples/stopped-orders.json --details --plain
```

The [sample](examples/stopped-orders.json) illustrates the supplied design. Its paths are example references. Marshal prints the supplied facts without checking file existence or inferring a status from a command's exit code.

- Use `--details`, or its alias `--verbose`, for technical notes, exact reference targets, and public activity.
- Write new integrations against the version 1 contract: `marshal report --schema` prints its JSON Schema, and [this sample](examples/stopped-orders.v1.json) uses it. It separates the task state from each check, records expected and observed results, and names who owns the next step. The older format of the first sample still renders.
- Use `--check` to validate a report without printing it, and `--format markdown` for a host that renders Markdown.
- Marshal never turns a doubtful report into a success. A success claim with a failed or pending required check renders as `CONFLICT`. A report that cannot be validated renders as `REPORT INCOMPLETE` with the outcome unknown.
- Exit status: `0` when the report is accepted, `1` when Marshal rejected input and printed a fallback, `2` for a usage error.
- Claude Code can also load this repository as a plugin: `/plugin marketplace add PyModel/Marshal`, then `/plugin install marshal@marshal`. The plugin applies the Marshal output style to every session and replaces your selected output style while it is enabled.
- The first view is compact: one outcome, short bullets, one line per check, and each reference once. Verified reasons, per-item citations and the `details` text belong to the second layer. `--details` shows it, and so does `"detail_level": "full"`, which an agent sets for a verbose reply. The level follows the request and never the output device: a pipe, a capture or a missing terminal gets the same compact view. `--export` and `--check` always keep the whole record.
- Without `--width`, prose wraps at 88 columns or at the terminal width, whichever is smaller. An exact target such as a path or a command is never wrapped.
- Use `--plain` for an undecorated transcript. Set a nonempty `NO_COLOR` to disable automatic color. Status labels remain visible.
- Use `--stream` for successive JSON objects. Send only changes during routine progress. Include all open concerns in a requested snapshot.
- Use `--export FILE` for an ordered JSONL record of the public events. The file must be new. Only send public logs and commands into the stream.

```jsonl
{"progress":"P50 retry started. No result yet."}
{"activity":"Read results.tsv"}
{"failure":{"title":"P50","text":"The runtime could not read the input. Check the file permissions before retrying."}}
{"status":"needs attention","headline":"P50 could not start.","action":"No response requested.","next":"Retry after the input is readable."}
```

Progress replaces the current line only on an interactive terminal. Failures print immediately and remain in the transcript. The report formatter controls Marshal's output. An agent host that owns its own tool rows must send public events to this command to use the same layout.
