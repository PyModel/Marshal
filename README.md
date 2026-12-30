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

Use `marshal setup --preview` to inspect the changes, `marshal setup --offline` for
bundled instructions only, and `marshal setup --uninstall` to remove the integration.
See [installation and update details](INSTALL.md) for file locations and conflicts.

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

- Use `--details` for technical notes, complete references, and public activity. Redirected reports always include full reference targets.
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
