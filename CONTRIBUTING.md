# Contributing to Marshal

Start with a small reproduction in an empty home. Describe the CLI version, terminal
width, input and observed result. Use synthetic sessions and redact private paths.

## Local checks

Use the Rust version in Cargo.toml or a newer stable release. Install Node.js 22+ for
host tests. Run the following from the repository root.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-features --all-targets -- -D warnings
cargo test --locked --all-features --all-targets
cargo build --locked --release
target/release/marshal run-evals validate
node --test tests/*.test.mjs
cargo deny check advisories licenses sources
```

For CLI integration changes, run `bash tests/agy.sh` with AGY, tmux and Node.js.
Run `node tests/discovery.mjs` with Codex, Claude Code, Pi, OMP, OpenCode and tmux.
The discovery test runs independent host probes concurrently and waits for every result.
The legacy hook suite starts up to four independent processes per batch. Give each
case a separate home. Keep checks that change the same flag in sequence.
Both tests use disposable homes. They check discovery and lifecycle without submitting a
model task. Include the CLI versions and any checks you could not run.

## Where changes belong

- Edit the default instructions in [the report skill](skills/marshal-report/SKILL.md). Rules that
  every reply needs go above its `## On-demand rules` heading, and a test keeps that part
  under 12,500 bytes. Copy that part into `output-styles/marshal.md` and `rules/AGENTS.md`. Copy the rules and both skills into
  `plugins/marshal-codex/`. Tests compare all of them.
  Keep the report JSON schema, fixtures and stream examples in sync.
- The repository root is the plugin for Claude Code, AGY, Pi and OMP. Codex has its own small
  plugin in `plugins/marshal-codex/`, because every changed file there makes each user review
  the hook again. Keep other files and a version number out of it.
- Keep host paths and ownership checks in `src/install/`. Test repeated runs, changed
  files, offline operation, partial failures and removal.
- Keep the optional accessibility skill and its Cursor copy synchronized under
  `plugins/marshal/`. Check the affected adapters when changing plugin metadata.
- Keep new Rust source files below 1,000 lines. Preserve the CLI's output, diagnostics,
  return codes and file effects. Add a regression case for changed behavior.

Open a focused pull request with the problem, solution and verification. Explain any
configuration, permission or compatibility impact. Use your own Git identity. See the
[MIT license](LICENSE) and [security reporting instructions](SECURITY.md).

## Releases

A release bot (release-please) opens a release pull request after changes reach main.
Every release raises the minor version: 0.1.0, 0.2.0, and later 0.99.0, 0.100.0. The
major and patch numbers do not change. Merging the release pull request creates the tag
and the GitHub release. The bot updates Cargo.toml, Cargo.lock and every plugin manifest,
so do not edit a version number by hand. Use Conventional Commits titles (feat:, fix:)
so that the bot can build the changelog.

## Continuous integration and releases

- `ci.yml` runs the checks above on Linux and macOS for every pull request and for `main`.
- `pr-title.yml` requires a Conventional Commits title, such as `fix(report): keep the width`.
- `release-please.yml` keeps one release pull request open. Merging it creates a draft
  release and its tag.
- `homebrew-tap.yml` copies the generated formula to `PyModel/homebrew-tap` after a release.
- `stable.yml` moves the `stable` branch to the tag of a published release. The plugins install
  and update from that branch, so do not push to it.
- `release.yml` builds the binaries for that tag and publishes the release. `dist` generates
  this file: change `dist-workspace.toml`, then run `dist generate`.
