#!/bin/sh
# Install the Marshal plugin in every coding agent on this computer, with automatic updates.
#   curl -fsSL https://raw.githubusercontent.com/PyModel/Marshal/stable/install.sh | sh
# Name agents to limit it: ... | sh -s -- claude codex
set -u
repo=PyModel/Marshal
# This branch moves only when a release is published.
branch=stable
manifest="$HOME/.marshal-install/manifest.json"
failed=0
installed=0

# Claude Code leaves updates off for a marketplace until its settings say otherwise.
# A choice that the user already made stays.
claude_updates() {
  command -v node >/dev/null 2>&1 && node -e '
    const fs = require("node:fs");
    const file = process.argv[1];
    const settings = JSON.parse(fs.readFileSync(file, "utf8"));
    const entry = settings.extraKnownMarketplaces.marshal;
    if (entry.autoUpdate === undefined) {
      entry.autoUpdate = true;
      fs.writeFileSync(file, JSON.stringify(settings, null, 2) + "\n");
    }
  ' "${CLAUDE_CONFIG_DIR:-$HOME/.claude}/settings.json" 2>/dev/null
}

# Each agent gets the latest release, also when the plugin is already there.
install_one() {
  case $1 in
    claude)
      claude plugin marketplace add "$repo#$branch" &&
        claude plugin marketplace update marshal && claude plugin install marshal@marshal &&
        claude plugin update marshal@marshal || return 1
      claude_updates || echo "claude: turn on updates in /plugin > Marketplaces > marshal > Auto-update."
      ;;
    codex)
      codex plugin marketplace add "$repo" --ref "$branch" &&
        codex plugin marketplace upgrade marshal && codex plugin add marshal@marshal || return 1
      echo "codex: open /hooks and trust the Marshal hook. Codex skips the rules until then."
      ;;
    agy) agy plugin install "https://github.com/$repo/tree/$branch" ;;
    pi) pi install "git:github.com/$repo@$branch" && pi update --extension "git:github.com/$repo" ;;
    omp)
      # The add command refuses a marketplace that is already there.
      omp plugin marketplace add "$repo" || omp plugin marketplace update marshal || return 1
      omp plugin install --force marshal@marshal
      ;;
  esac
}

main() {
  named=$#
  [ "$named" -gt 0 ] || set -- claude codex agy pi omp
  for host in "$@"; do
    case $host in
      claude | codex | agy | pi | omp) ;;
      *) echo "Unknown agent: $host. Use claude, codex, agy, pi or omp." >&2; exit 2 ;;
    esac
  done
  for host in "$@"; do
    if ! command -v "$host" >/dev/null 2>&1; then
      [ "$named" -eq 0 ] || { echo "$host: not found on PATH" >&2; failed=1; }
    elif grep -qs "\"$host\": \"" "$manifest"; then
      echo "$host: skipped, because marshal setup manages it. To switch, run marshal setup --uninstall --hosts $host first."
    # A pipe can hold this script, so the agents must not read from it.
    elif install_one "$host" </dev/null; then
      installed=$((installed + 1))
      echo "$host: installed"
    else
      echo "$host: installation failed" >&2
      failed=1
    fi
  done
  [ "$installed" -eq 0 ] || echo "Start a new agent session to load the rules."
  exit "$failed"
}

main "$@"
