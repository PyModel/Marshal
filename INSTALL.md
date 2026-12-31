# Install Marshal

There are two ways. Choose one for each agent, or the agent can load the rules twice.

- **As a plugin** · Each agent installs Marshal with its own plugin manager. No Rust needed.
- **With `marshal setup`** · The `marshal` command writes the rules. It also covers OpenCode
  and the verbose default.

## Install as a plugin

```sh
curl -fsSL https://raw.githubusercontent.com/PyModel/Marshal/stable/install.sh | sh
```

The script runs the commands below for each agent on PATH. Name agents to limit it:
`| sh -s -- claude codex`. It skips an agent that `marshal setup` manages. Run it again at any
time. Start a new session afterward.

| Agent | Install | Remove |
| --- | --- | --- |
| Claude Code | `claude plugin marketplace add PyModel/Marshal#stable`<br>`claude plugin install marshal@marshal` | `claude plugin uninstall marshal@marshal` |
| Codex | `codex plugin marketplace add PyModel/Marshal --ref stable`<br>`codex plugin add marshal@marshal` | `codex plugin remove marshal@marshal` |
| AGY | `agy plugin install https://github.com/PyModel/Marshal/tree/stable` | `agy plugin uninstall marshal` |
| Pi | `pi install git:github.com/PyModel/Marshal@stable` | `pi remove git:github.com/PyModel/Marshal` |
| OMP | `omp plugin marketplace add PyModel/Marshal`<br>`omp plugin install marshal@marshal` | `omp plugin uninstall marshal@marshal` |

Codex does not run the hook of a new plugin until you trust it. Open `/hooks` in Codex and
trust the Marshal hook. The hook only prints the rules file. Codex asks again after an update
changes the Marshal rules or skills, and it skips the rules until you approve. For Codex without
these reviews, use `marshal setup --hosts codex` instead.

### How the plugin updates

Each new release reaches every agent automatically. The plugins follow the `stable` branch, which
moves only when a release is published. A merge into `main` changes nothing for them.

| Agent | What updates it |
| --- | --- |
| Claude Code | Claude Code, after a session starts. The script turns this on. By hand, use `/plugin` > Marketplaces > marshal > Auto-update. |
| Codex | Codex, when it starts. New rules need your review in `/hooks`. |
| AGY, Pi, OMP | Marshal, once a day. A new session runs the agent's own update command in the background. AGY needs Node.js for this. |

- **When it applies** · A session keeps the rules it started with. The next one loads the update.
- **Without a network** · The installed version stays, and Marshal tries again the next day.
- **Turn it off** · Set `MARSHAL_AUTO_UPDATE=0` for AGY, Pi and OMP. In Claude Code, turn off
  Auto-update for the marketplace.
- **Now** · Run the install script again for AGY and Codex. For the others, run
  `claude plugin marketplace update marshal && claude plugin update marshal@marshal`,
  `pi update --extension git:github.com/PyModel/Marshal`, or
  `omp plugin marketplace update marshal && omp plugin upgrade marshal@marshal`.
- **Trust** · A release brings new instructions and hook code from this repository. Treat its
  maintainers as trusted authors.

## Install with marshal setup

Run this line from the repository root as your normal user. Put Cargo's bin directory on PATH first.

```sh
cargo install --locked --path . && marshal setup
```

Use Rust 1.101 or later. macOS needs a launchd GUI session. Linux needs a running systemd
user manager. The daily refresh uses curl. AGY uses Node.js for the SessionStart hook.
For a machine without a scheduler, run `marshal setup --offline` after installing the binary.

## Choose the agents

- **First run in a terminal** · Setup lists the six agents and marks the ones it finds in
  your home directory. Type numbers to switch them, `a` for all, `n` for none, then Enter.
- **Without a terminal** · Setup installs for all six, as before.
- **By option** · `marshal setup --hosts codex,claude` installs for exactly that set. On an
  existing installation, an agent that you leave out is removed. Setup without the option
  keeps the current set.
- **Remove one agent** · `marshal setup --uninstall --hosts pi` removes Pi and keeps the rest.
- **A conflict on one agent** · Setup names the agent and the remedy. Leave that agent out
  with `--hosts` to install for the others.

With Homebrew, `brew install pymodel/tap/marshal` installs the binary from a release.

## What changes

Run `marshal setup --preview` for the exact list of proposed files. The installer uses
the standard locations below under your home directory. It can configure hosts before
you install their CLIs. Start a fresh session to load the rules.

| Host | Default instructions | Manual entry |
| --- | --- | --- |
| AGY | `.gemini/config/plugins/marshal` and `.gemini/antigravity-cli/.marshal-always` | `agy plugin list --json` |
| Codex | `.codex/AGENTS.md` | Skills list |
| Claude Code | `.claude/CLAUDE.md` | `/marshal-report` |
| Pi | `.pi/agent/AGENTS.md` | `/skill:marshal-report` |
| OMP | `.omp/agent/AGENTS.md` | `/skill:marshal-report` |
| OpenCode | `.config/opencode/AGENTS.md` | `/skills` |

The five Markdown hosts also receive `skills/marshal-report/SKILL.md` beside their instruction
file. AGY gets both skills and a session hook. Enable a disabled plugin with
`agy plugin enable marshal`. Host trust settings, project policies, custom config directories,
and clients that deliberately disable instructions or extensions can affect discovery.
When you use a custom home, inspect `marshal report --instructions` and install the rules
through your host's instruction editor.

The default profile shapes public replies. To get the terminal colors, hanging indents and
activity controls, pipe structured agent output to `marshal report`. The host controls its own
tool rows. Inspect [the input example](examples/stopped-orders.json) for the JSON structure.

## AGY activation

After `marshal setup`, the report rules are on by default in every new AGY session.

1. Setup copies the plugin to `~/.gemini/config/plugins/marshal` and creates an empty flag
   file, `~/.gemini/antigravity-cli/.marshal-always`.
2. AGY runs the plugin's `SessionStart` hook at the start of each session.
3. The hook looks for the flag file. If the file exists, the hook adds the `marshal-report`
   rules to the session as a system message. If not, the hook adds nothing.

| Goal | Command | Effect |
| --- | --- | --- |
| Off, plugin kept | Delete `~/.gemini/antigravity-cli/.marshal-always` | No rules in new sessions. The `marshal-report` skill stays available by name. Setup, the daily refresh and removal keep working, and they leave the rules off. Create the empty file again to turn them on. |
| Off completely | `agy plugin disable marshal` | AGY loads no hook and no skill. `agy plugin enable marshal` turns it on again. |
| Remove | `marshal setup --uninstall` | Removes Marshal from every agent. Add `--hosts agy` to remove it from AGY only. |
| Check | `marshal manage-install status --agent agy --user` | Compares the installed files with the manifest. |

- A plugin installed with `agy plugin install` does not use the flag file. AGY loads its rules
  from `rules/AGENTS.md` while the plugin is enabled.
- A change applies to new sessions only. A session keeps the rules it started with, and no
  command inside a session removes them.
- The hook needs Node.js. Without it the hook cannot run, so no rules are added.

## Updates and removal

- **Daily** · A user LaunchAgent or systemd timer runs the installed executable with
  `setup --refresh`. Keep the binary at its installed path. The task fetches the report
  skill from this repository's `main` branch over HTTPS. It validates the Markdown structure
  and checks managed hashes before applying changes. Treat the maintainers of this branch
  as trusted authors of your agent instructions.
- **Now** · Run `marshal setup --refresh` for current rules. A failed download leaves your
  installed rules in place. Run the Cargo installation line again to upgrade the binary,
  native hooks and bundled assets.
- **Reply mode** · Run `marshal setup --mode verbose` or `marshal setup --mode concise` to
  change the default of every new session. The manifest records a verbose choice, so setup
  and the daily refresh keep it. See [reply modes](README.md#reply-modes).
- **Local rules** · Run `marshal setup --offline` to restore the bundled version and remove
  daily updates. This works from a checkout before the remote has a main branch.
- **Remove** · Run `marshal setup --uninstall` before `cargo uninstall marshal`. The first
  command stops daily updates and removes managed instructions. Local rules outside the
  markers stay in place. The shared installer manifest lives in `~/.marshal-install`.

Marshal refuses linked targets, conflicting managed profiles and edited blocks.
Inspect the named file if setup stops. Reconcile any local edits before retrying.
Use the same binary path for installation and removal.

## Other integrations

The original on-demand accessibility skill and platform adapters live in
[plugins/marshal](plugins/marshal/). Use `marshal manage-install list` for supported modes
and `marshal manage-install --help` for the full interface. Each profile has its own
activation rules. Choose one profile per host.
