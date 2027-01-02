<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/logos/marshal-banner-reverse.svg">
  <img alt="Marshal" width="300" src="docs/brand/logos/marshal-banner-color.svg">
</picture>

**Agent output. In order.**

Short, clear and honest replies from your AI coding agent.

[![CI](https://github.com/PyModel/Marshal/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/PyModel/Marshal/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.101+](https://img.shields.io/badge/rust-1.101%2B-orange.svg)](https://www.rust-lang.org/tools/install)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey.svg)](INSTALL.md)
[![Agents](https://img.shields.io/badge/agents-6%20supported-brightgreen.svg)](#works-with)

[What it does](#what-it-does) · [Install](#install) · [Reply modes](#reply-modes) · [Commands](#commands) · [Learn more](#learn-more)

</div>

## What it does

AI coding agents often answer with a wall of text. You have to hunt for the result, and you
cannot tell what was really tested.

Marshal gives your agent one set of Plain English writing rules. After that, every reply and human-read text (reports, pull requests, commit messages, code comments, tickets and notes):

- **Starts with the answer.** The result comes first, not a greeting or a recap.
- **Reads clearly the first time.** Sentences stay short (20 prose words or fewer), active and free of filler or telegram style.
- **Is honest about checks.** It says what passed, what failed and what did not run.
- **Tells you what to do next.** Required decisions sit on their own line with advice and a reason.

The writing rules are inspired by [ASD-STE100 Simplified Technical English](https://www.asd-ste100.org/), without using its approved dictionary or claiming compliance. See [Plain English writing](docs/plain-english.md).

You install it once. It then works in every new session.

### Before and after

Without Marshal, a simple question can get 250 words under several headings. With Marshal,
the same question gets this:

```text
Parcel-sort is a Go service that assigns parcels to delivery routes.

- Routing · The service groups parcels by postcode and vehicle capacity.
- API · One HTTP endpoint accepts a batch and returns the route plan.
- Verification · On a1b2c3d, 212 unit tests passed and the runner skipped 3.
- Not run · Integration tests and the live deployment did not run.
```

The project in this example is invented. It shows the shape of a reply.

### Works with

AGY, Codex, Claude Code, Pi, OMP and OpenCode. One command sets up the ones you use.

## Install

### As a plugin

This line installs Marshal in every agent it finds: Claude Code, Codex, AGY, Pi and OMP.
It needs no Rust. It works from release 0.2.0 on.

```sh
curl -fsSL https://raw.githubusercontent.com/PyModel/Marshal/stable/install.sh | sh
```

- **Some agents only** · End the line with `| sh -s -- claude codex`.
- **Updates** · All five agents get each new release automatically.
- **Codex** · Open `/hooks` and trust the Marshal hook. Codex skips the rules until then, and it
  asks again when an update changes them.
- **By hand** · See the [commands for each agent](INSTALL.md#install-as-a-plugin).

### With the marshal command

Use this way for OpenCode, for a verbose default, or for the `marshal report` command. Choose
one way for each agent, or the agent can load the rules twice.

You need [Rust](https://www.rust-lang.org/tools/install) 1.101 or later and `curl`.

```sh
cargo install --git https://github.com/PyModel/Marshal.git --branch main --locked && marshal setup
```

Setup lists the coding agents that it finds and lets you pick. Then restart your agent.

With Homebrew, once the first release is published:

```sh
brew install pymodel/tap/marshal && marshal setup
```

- **From a copy of this repository** · Run `cargo install --path . --locked && marshal setup`.
- **Look before you change anything** · `marshal setup --preview` lists the changes and
  writes nothing.
- **Pick the agents yourself** · `marshal setup --hosts codex,claude` installs for those two
  only. Run it again with another list to change the set.
- **Daily updates** · Setup adds a daily refresh of the rules, through launchd on macOS or a
  systemd user timer on Linux. `marshal setup --offline` skips it.
- **AGY** · AGY also needs Node.js for its session hook.

See [installation and update details](INSTALL.md) for file locations and conflicts.

## Reply modes

Marshal has two modes. Setup asks which one you want the first time. Press Enter to keep
concise.

| Mode | You get | Turn it on |
| --- | --- | --- |
| Concise (default) | The shortest reply that answers | `marshal setup --mode concise` |
| Verbose | An overview, then the full detail | `marshal setup --mode verbose` |

- **For one session** · Say "verbose mode" or "concise mode" to your agent.
- **For one question** · Ask "in detail" for a long reply, or "brief" for a short one.

See [reply modes in detail](docs/reply-modes.md).

## Commands

| Command | What it does |
| --- | --- |
| `marshal setup` | Installs or updates the rules |
| `marshal setup --preview` | Shows the changes first |
| `marshal setup --mode verbose` | Changes the default mode |
| `marshal setup --hosts codex,claude` | Chooses the agents |
| `marshal setup --uninstall` | Removes Marshal again |
| `marshal report FILE` | Prints a JSON report as text |
| `marshal --help` | Lists every command |

`marshal report` is for tools that produce reports as JSON. See
[the report command](docs/report-command.md).

## Learn more

- [Plain English writing](docs/plain-english.md): sentence rules, artifact formats, example and ASD-STE100 note.
- [Installation and update details](INSTALL.md): file locations, conflicts and AGY controls.
- [Reply modes in detail](docs/reply-modes.md): every way to switch, and what loads when.
- [The report command](docs/report-command.md): the JSON format, streaming and options.
- [Contribution guide](CONTRIBUTING.md): how to build, test and change Marshal.
- [Security reporting](SECURITY.md) and the [MIT license](LICENSE).
- [Brand guide](docs/brand/guide/Marshal-Brand-Guide.pdf), with the
  [color mark](docs/brand/marks/marshal-mark-color.svg), the
  [reverse mark](docs/brand/marks/marshal-mark-reverse.svg) and the
  [palette](docs/brand/integration/marshal-tokens.css).
