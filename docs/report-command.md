# The report command

`marshal report` turns an agent's public JSON into a readable report. Agents write plain
text by default. Use this command when a tool or a terminal integration produces JSON.

## Try it

```sh
cargo run --quiet -- report examples/stopped-orders.json --width 80
cargo run --quiet -- report examples/stopped-orders.json --details --plain
```

The [sample](../examples/stopped-orders.json) illustrates the supplied design. Its paths are
example references. Marshal prints the supplied facts without checking file existence or
inferring a status from a command's exit code.

## Connect an agent

- For skill-aware agents, copy [marshal-report](../skills/marshal-report/SKILL.md) into the
  host's project skill directory as `marshal-report/SKILL.md`.
- For agents that accept Markdown instructions, use `marshal report --instructions` to print
  the same rules.
- For a terminal integration, send public events to `marshal report --stream`. Pass the
  agent's public JSON to the executable through stdin or a file.

## Options

- Use `--details`, or its alias `--verbose`, for technical notes, exact reference targets,
  and public activity.
- Write new integrations against the version 1 contract: `marshal report --schema` prints
  its JSON Schema, and [this sample](../examples/stopped-orders.v1.json) uses it. It
  separates the task state from each check, records expected and observed results, and names
  who owns the next step. The older format of the first sample still renders.
- Use `--check` to validate a report without printing it, and `--format markdown` for a host
  that renders Markdown.
- Use `--plain` for an undecorated transcript. Set a nonempty `NO_COLOR` to disable automatic
  color. Status labels remain visible.
- Use `--export FILE` for an ordered JSONL record of the public events. The file must be new.
  Only send public logs and commands into the stream.
- Without `--width`, prose wraps at 88 columns or at the terminal width, whichever is
  smaller. An exact target such as a path or a command is never wrapped.

## Behavior

- Marshal never turns a doubtful report into a success. A success claim with a failed or
  pending required check renders as `CONFLICT`. A report that cannot be validated renders as
  `REPORT INCOMPLETE` with the outcome unknown.
- Exit status: `0` when the report is accepted, `1` when Marshal rejected input and printed a
  fallback, `2` for a usage error.
- The first view is compact: one outcome, short bullets, one line per check, and each
  reference once. Verified reasons, per-item citations and the `details` text belong to the
  second layer. `--details` shows it, and so does `"detail_level": "full"`, which an agent
  sets for a verbose reply. The level follows the request and never the output device.
  `--export` and `--check` always keep the whole record.

## Streaming

Use `--stream` for successive JSON objects. Send only changes during routine progress, and
include all open concerns in a requested snapshot. Use `progress` for replaceable text,
`activity` for routine events, and `failure` for an error with its effect and next action.

```jsonl
{"progress":"P50 retry started. No result yet."}
{"activity":"Read results.tsv"}
{"failure":{"title":"P50","text":"The runtime could not read the input. Check the file permissions before retrying."}}
{"status":"needs attention","headline":"P50 could not start.","action":"No response requested.","next":"Retry after the input is readable."}
```

Progress replaces the current line only on an interactive terminal. Failures print
immediately and remain in the transcript. The report formatter controls Marshal's output. An
agent host that owns its own tool rows must send public events to this command to use the
same layout.

## Build the CLI

Run `cargo build --release --locked` from the checkout. Run `target/release/marshal --help`
to list commands. Copy the executable to a directory on your PATH.

- The executable embeds the plugin and evaluation assets from
  [plugins/marshal/](../plugins/marshal/).
- In the workspace, builds under `target/` read those assets from the checkout. Set
  `MARSHAL_ROOT` to use an explicit plugin root.
- A standalone build writes packages under the current directory by default. Host probes
  still require the host executable.
