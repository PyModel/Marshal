#!/usr/bin/env bash
# Run the actual plugin manager in a private tmux server without access to user configuration.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd -P)
for tool in agy tmux node; do
  command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }
done
tmp=$(mktemp -d /tmp/marshal-agy.XXXXXXXX)
socket="$tmp/tmux.sock"
# shellcheck disable=SC2317,SC2329 # Called by the EXIT trap. Older ShellCheck reports SC2317.
cleanup() {
  tmux -S "$socket" kill-server 2>/dev/null || true
  if [[ "$tmp" == /tmp/marshal-agy.???????? && -d "$tmp" && ! -L "$tmp" ]]; then
    rm -rf -- "$tmp"
  fi
}
trap 'cleanup' EXIT
mkdir -p "$tmp/home" "$tmp/package/docs/brand" "$tmp/work"
cp "$root"/{plugin.json,hooks.json,LICENSE} "$tmp/package/"
cp -R "$root"/{hooks,skills} "$tmp/package/"
cp -R "$root/docs/brand/marks" "$tmp/package/docs/brand/"
export HOME="$tmp/home"
cat > "$tmp/check" <<'CHECK'
set -euo pipefail
cd "$HOME/../work"
pkg="$HOME/../package"
agy --version
agy plugin validate "$pkg" --strict
agy plugin install "$pkg"
verify() {
  agy plugin list --json | node -e '
    const plugins = JSON.parse(require("node:fs").readFileSync(0, "utf8"));
    const p = plugins.find(item => item.name === "marshal");
    const assert = require("node:assert/strict");
    assert.equal(p.enabled, process.argv[1] === "enabled");
    assert.deepEqual(p.skills.sort(), ["marshal", "marshal-report"]);
    assert.deepEqual(p.hooks, ["marshal"]);
    assert.ok(p.path.startsWith(process.env.HOME + "/"));
    console.log(p.path);
  ' "$1"
}
installed=$(verify enabled)
echo "Enabled: marshal, marshal-report and SessionStart"
agy plugin validate "$installed" --strict
hook="$installed/hooks/agy-always-on.mjs"
[[ $(node "$hook" <<< '{}') == '{}' ]]
mkdir -p "$HOME/.gemini/antigravity-cli"
flag="$HOME/.gemini/antigravity-cli/.marshal-always"
touch "$flag"
node "$hook" <<< '{}' | node -e '
  const data = JSON.parse(require("node:fs").readFileSync(0, "utf8"));
  const message = data.injectSteps[0].systemMessage.systemMessage;
  if (!message.includes("User-facing reports") || message.includes("name: marshal-report")) process.exit(1);
'
mv "$flag" "$HOME/flag.off"
[[ $(node "$hook" <<< '{}') == '{}' ]]
echo "Hook: off, on, off"
agy plugin disable marshal
verify disabled >/dev/null
agy plugin enable marshal
verify enabled >/dev/null
agy plugin uninstall marshal
"$BIN" setup --offline --mode concise --hosts agy
installed=$(verify enabled)
node "$installed/hooks/agy-always-on.mjs" <<< '{}' | grep -q 'User-facing reports'
"$BIN" report --plain --width 80 "$EXAMPLE"
"$BIN" setup --uninstall
agy plugin list --json | node -e '
  const plugins = JSON.parse(require("node:fs").readFileSync(0,"utf8")) ?? [];
  if (plugins.some(p => p.name === "marshal")) process.exit(1);
'
echo "PASS: isolated AGY plugin lifecycle"
CHECK
# shellcheck disable=SC2016 # The inner shell expands these, in the private environment.
env -i BIN="$root/target/release/marshal" EXAMPLE="$root/examples/stopped-orders.json" HOME="$HOME" PATH="$PATH" TERM=xterm-256color LANG=C.UTF-8 \
  tmux -f /dev/null -S "$socket" new-session -d -s marshal -x 96 -y 45 -c "$tmp" bash -c \
  'bash "$HOME/../check"; echo "$?" > "$HOME/../status"; exec sleep 60'
for ((i=0; i<300; i++)); do
  [[ -s "$tmp/status" ]] && break
  sleep 0.1
done
tmux -S "$socket" capture-pane -pt marshal -S -200 | sed '/^[[:space:]]*$/d'
[[ -s "$tmp/status" ]] && exit "$(cat "$tmp/status")"
echo "AGY smoke test timed out" >&2
exit 1
