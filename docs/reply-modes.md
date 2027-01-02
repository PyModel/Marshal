# Reply modes in detail

Marshal has two reply modes. Setup shows them on the first installation and asks which one
to use. Press Enter, or run it without a terminal, to keep concise.

| Mode | Reply | Turn it on |
| --- | --- | --- |
| Concise (default) | One outcome sentence and three to five bullets for a question, a short report for a finished task. | `marshal setup --mode concise`, or say "concise mode". |
| Verbose | An overview of about 100 to 180 words, then the complete detail in sections. | `marshal setup --mode verbose`, or say "verbose mode". |

## Switching

- `marshal setup --mode` changes the default of every new session. Setup without the option
  and the daily refresh keep the mode that you chose. On an existing installation it changes
  only the mode: daily updates stay on or off as they were.
- A phrase in a session changes that session only.
- One request can ask for the other mode: "in detail", "complete" or "tell me all about" gets
  a verbose reply, and "brief" or "summary" gets a concise one.
- The output device never changes the mode. A pipe, a capture or a missing terminal gets the
  same reply as the terminal.
- The Claude Code plugin's output style is always concise. Say "verbose mode" in a session
  there, or use `marshal setup --mode verbose`, which writes the user instructions.
- The prompt cannot block an installation. It accepts three answers, and it keeps concise
  after a closed input. Pass `--mode` in a script that runs setup in a terminal.

## What loads in a session

- A concise session loads only the short rules, under 12,500 bytes. The verbose layout
  and the JSON contract sit below the `## On-demand rules` heading of the skill: the agent
  reads them through the installed `marshal-report` skill when a reply needs them. That copy
  follows the daily refresh. `marshal report --instructions` prints the copy built into the
  binary, as a fallback. A verbose default loads everything in every session.
- Reply modes (`concise` and `verbose`) govern user-facing replies only. The Plain English
  writing rules in the core apply to every human-read text (replies, reports, pull requests,
  commit messages, code comments, tickets and notes) without changing code or machine output.
  See [Plain English writing](plain-english.md).
- The rules also give an exact reply layout, a list of things never to write, the wording
  for an empty, failed, partial or stale result, and a limit of two retries for a transient
  failure.

## AGY

In AGY, the rules are on by default after `marshal setup`: a session hook adds them to every
new session as a system message. Turn them off with `agy plugin disable marshal`.
See [AGY activation](../INSTALL.md#agy-activation) for the flag file and the other controls.
