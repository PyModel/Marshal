#!/usr/bin/env sh
# SessionStart hook: injects the full marshal ruleset when the user has
# opted in by creating $CLAUDE_CONFIG_DIR/.marshal-always (default ~/.claude).
# When CLAUDE_CODE_SUBPROCESS_ENV_SCRUB=1 strips CLAUDE_CONFIG_DIR, checks the
# parent of /plugins/cache/ before falling back to ~/.claude. Codex looks in
# $CODEX_HOME (default ~/.codex) first.
# Never blocks session start: any failure exits 0.
#
# POSIX fallback for environments where the default Node hook cannot run. It
# works with sh on macOS/Linux and Git Bash on Windows without a Node install.

# Resolve the script directory cleanly so SKILL.md and cache-parent lookup work
# even if $0 is a relative path.
script_dir=$(cd -- "$(dirname -- "$0")" 2>/dev/null && pwd) || exit 0

codex_flag=
if [ -n "$CODEX_HOME" ]; then
  codex_flag="$CODEX_HOME/.marshal-always"
else
  case "$script_dir" in
    */.codex/*) codex_flag="$HOME/.codex/.marshal-always" ;;
  esac
fi

if [ -n "$QODER_PLUGIN_ROOT" ]; then
  flag_path="${QODER_CONFIG_DIR:-$HOME/.qoder}/.marshal-always"
elif [ -n "$codex_flag" ] && [ -f "$codex_flag" ]; then
  flag_path="$codex_flag"
elif [ -n "$CLAUDE_CONFIG_DIR" ]; then
  flag_path="$CLAUDE_CONFIG_DIR/.marshal-always"
else
  flag_path="$HOME/.claude/.marshal-always"
  if [ -z "$PLUGIN_ROOT" ] || [ -n "$CLAUDE_PLUGIN_ROOT" ]; then
    case "$script_dir" in
      */plugins/cache/*)
        cache_root="${script_dir%%/plugins/cache/*}"
        if [ -n "$cache_root" ] && [ -f "$cache_root/.marshal-always" ]; then
          flag_path="$cache_root/.marshal-always"
        fi
        ;;
    esac
  fi
fi

# Only fire when the user has opted in.
[ -f "$flag_path" ] || exit 0

skill_path="$script_dir/../skills/marshal/SKILL.md"
[ -f "$skill_path" ] || exit 0

# Read one chunk of stdin: hosts write the small session payload at once. A host
# that never writes must not hold up the session, so give up after two seconds.
read_payload() {
  [ -t 0 ] && return
  exec 3<&0
  dd bs=65536 count=1 <&3 2>/dev/null &
  reader=$!
  (
    exec 3<&-
    sleep 2
    kill "$reader"
  ) >/dev/null 2>&1 &
  watchdog=$!
  exec 3<&-
  wait "$reader"
  kill "$watchdog"
}

# After a compaction or a resume, succeed when the user's latest mode switch in
# the transcript turned ADHD mode off.
#
# This ports mode-phrases.mjs without a JSON parser: it matches phrases in the
# raw JSONL. Unlike the Node hook, it takes every content/text/message/prompt
# string of a user record as typed text, and it does not decode \u escapes.
stopped_in_transcript() {
  payload=$(read_payload)
  printf '%s\n' "$payload" |
    grep -Eq '"source"[[:space:]]*:[[:space:]]*"(compact|resume)"' || return 1
  transcript=$(printf '%s\n' "$payload" |
    sed -n 's/.*"transcript_path"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' |
    sed 's/\\\(.\)/\1/g')
  [ -f "$transcript" ] || return 1

  # The 16 MiB window matches the Node hook. LC_ALL=C matches curly quotes as
  # bytes. Escaped quotes become \047, so a remaining " always ends a string.
  tail -c 16777216 "$transcript" | LC_ALL=C grep -Ei 'adhd|normal|marshal' |
    LC_ALL=C awk '
      BEGIN {
        text = "\"(content|text|message|prompt)\"[ ]*:[ ]*\"[ \n]*"
        prefix = "((please|ok|okay)[,.!]? +)*"
        stop = "(stop adhd mode|normal mode|turn off adhd mode|adhd mode off)"
        start = "(adhd mode on|turn on adhd mode|start adhd mode)"
        suffix = "([,.!]? +(please|now|thanks))*"
        opening = "[ `\047]*"
        ending = "[ \n`\047.!,;:]*\""
        separator = "( *[.,;:!]| *\n| +(and|then)[^a-z0-9_\"]| +(-|\342\200\223|\342\200\224) )"
        task = separator "[^\"]*[^] \n\"`\047.!,;:?()[-]"
        command = "(/(marshal:|skill:)?|[$])marshal"
        recorded = text "<command-[^\"]*<command-name>/(marshal:)?marshal</command-name>"
      }
      {
        line = tolower($0)
        if (line !~ /"role"[ ]*:[ ]*"user"|"type"[ ]*:[ ]*"(user|user_message|queued_command)"/) next
        if (line ~ /"(ismeta|iscompactsummary|issidechain)"[ ]*:[ ]*true/) next
        if (line ~ /"type"[ ]*:[ ]*"tool_result"/) next
        gsub(/\\[nr]/, "\n", line)
        gsub(/\\t/, " ", line)
        gsub(/  +/, " ", line)
        gsub(/\\"|\342\200[\230-\237]/, "\047", line)

        if (line ~ recorded) {
          stopped = line ~ /<command-args>[ \n]*(off|stop)[ \n]*<\/command-args>/
        } else if (line ~ (text command "[ \n]+(off|stop)[ \n]*\"")) {
          stopped = 1
        } else if (line ~ (text command "[ \n\"]")) {
          stopped = 0
        } else if (line ~ (text opening prefix start suffix ending)) {
          stopped = 0
        } else if (line ~ (text opening prefix stop suffix ending)) {
          stopped = 1
        } else if (line ~ (text prefix stop suffix task)) {
          stopped = 1
        }
      }
      END { exit !stopped }
    '
}
if stopped_in_transcript 2>/dev/null; then
  exit 0
fi

# Strip a leading YAML frontmatter block (--- ... --- at the very top of file).
# An unterminated fence is not frontmatter, so the whole file is kept unless the
# closing delimiter exists (two passes; matches the Node and PowerShell hooks).
# A leading UTF-8 byte order mark is dropped first; LC_ALL=C matches it as bytes.
body=$(LC_ALL=C awk '
  FNR == 1 { sub(/^\357\273\277/, "") }
  NR == FNR {
    if (NR == 1 && $0 ~ /^---[[:space:]]*$/) { in_fm = 1; next }
    if (in_fm && $0 ~ /^---[[:space:]]*$/)   { in_fm = 0; closed = 1 }
    next
  }
  FNR == 1 { strip = closed }
  strip && FNR == 1 && $0 ~ /^---[[:space:]]*$/ { skipping = 1; next }
  skipping && $0 ~ /^---[[:space:]]*$/          { skipping = 0; next }
  !skipping { print }
' "$skill_path" "$skill_path") || exit 0

printf 'ADHD MODE ACTIVE (always-on). The ruleset below applies to every response. "stop adhd mode" turns it off for this session; delete %s to turn always-on off for good.\n\n%s\n' \
  "$flag_path" "$body"
