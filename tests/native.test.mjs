// The plugins that each agent installs from this repository by itself, without marshal setup.
import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync,
  statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { setTimeout as delay } from "node:timers/promises";

const repo = resolve(".");
const codex = "plugins/marshal-codex";
const rules = readFileSync("rules/AGENTS.md", "utf8");
const json = file => JSON.parse(readFileSync(file, "utf8"));
const TWO_DAYS_AGO = new Date(Date.now() - 48 * 60 * 60 * 1000);

function fixture(t) {
  const home = realpathSync(mkdtempSync(join(tmpdir(), "marshal native-")));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  const path = file => join(home, file);
  const env = { HOME: home, PATH: [path("bin"), dirname(process.execPath), "/usr/bin", "/bin"].join(":"), LANG: "C" };
  const calls = () => existsSync(path("calls")) ? readFileSync(path("calls"), "utf8").trim().split("\n") : [];
  mkdirSync(path("bin"));
  // A stand-in for an agent. It records its arguments.
  function stub(name, script = "") {
    writeFileSync(path("bin/" + name), `#!/bin/sh\necho "${name} $*" >> "$HOME/calls"\n${script}\n`);
    chmodSync(path("bin/" + name), 0o755);
  }
  // Copy the parts that the hosts load to the place where the host keeps the plugin.
  function plugin(directory) {
    for (const part of ["rules", "hooks", "extensions", "package.json"]) {
      cpSync(join(repo, part), join(path(directory), part), { recursive: true });
    }
    return path(directory);
  }
  function run(command, args, options = {}) {
    const result = spawnSync(command, args, { cwd: home, env, encoding: "utf8", timeout: 15000, ...options });
    assert.ifError(result.error);
    return result;
  }
  // The update runs in the background, so wait for its record.
  async function recorded(count) {
    for (let i = 0; i < 100 && calls().length < count; i++) await delay(50);
    return calls();
  }
  return { home, path, env, calls, stub, plugin, run, recorded };
}

test("every host loads the same rules, and every manifest has the same version", () => {
  const style = readFileSync("output-styles/marshal.md", "utf8");
  assert.equal(style.slice(style.indexOf("\n---\n") + 5).trim(), rules.trim());
  for (const file of ["rules/AGENTS.md", "skills/marshal/SKILL.md", "skills/marshal-report/SKILL.md"]) {
    assert.equal(readFileSync(join(codex, file), "utf8"), readFileSync(file, "utf8"), file);
  }
  const { version } = json("package.json");
  for (const file of [".claude-plugin/plugin.json", "plugin.json"]) assert.equal(json(file).version, version, file);
  // The release bot must raise each of them, or the hosts see no new version.
  const bumped = json("release-please-config.json").packages["."]["extra-files"].map(file => file.path);
  for (const file of [".claude-plugin/plugin.json", "plugin.json", "package.json"]) {
    assert.ok(bumped.includes(file), file);
  }
  // Updates follow releases. OMP takes the branch from its catalog, the others from install.sh.
  assert.equal(json(".omp-plugin/marketplace.json").plugins[0].source.ref, "stable");
  // Codex asks for a new review when any file of its plugin changes, so a release alone changes none.
  assert.equal(json(".agents/plugins/marketplace.json").plugins[0].source.path, "./" + codex);
  assert.equal(json(join(codex, ".codex-plugin/plugin.json")).version, undefined);
  assert.ok(!bumped.some(file => file.startsWith(codex)));
});

test("the Codex hook prints the rules, unless marshal setup already installed them", t => {
  const { path, env, run } = fixture(t);
  const hook = json(join(codex, "hooks/hooks.json")).hooks.SessionStart[0].hooks[0];
  const start = extra => run("/bin/sh", ["-c", hook.command], { env: { ...env, PLUGIN_ROOT: join(repo, codex), ...extra } }).stdout;
  assert.equal(start(), rules);
  // Codex cuts a longer message. Four bytes for each token is its own estimate.
  assert.ok(rules.length / 4 < hook.additionalContextLimit);
  mkdirSync(path(".codex"));
  writeFileSync(path(".codex/AGENTS.md"), "Local rules\n");
  assert.equal(start(), rules);
  writeFileSync(path(".codex/AGENTS.md"), "<!-- marshal:managed:start -->\n");
  assert.equal(start(), "");
  assert.equal(start({ CODEX_HOME: path("elsewhere") }), rules);
});

for (const [name, directory, update] of [
  ["pi", ".pi/agent/git/github.com/PyModel/Marshal", ["pi update --extension git:github.com/PyModel/Marshal"]],
  ["omp", ".omp/plugins/cache/plugins/marshal___marshal___0.1.0",
    ["omp plugin marketplace update marshal", "omp plugin upgrade marshal@marshal"]],
]) {
  test(`the ${name} extension adds the rules once and updates once a day`, async t => {
    const { path, env, calls, stub, plugin, run, recorded } = fixture(t);
    stub(name);
    const entry = join(plugin(directory), json("package.json")[name].extensions[0]);
    // Load the extension the way the host does, and print what it does with two prompts.
    const script = `
      const handlers = {};
      (await import(process.argv[1])).default({ on: (event, handler) => { handlers[event] = handler; } });
      handlers.session_start();
      const ask = systemPrompt => handlers.before_agent_start({ systemPrompt })?.systemPrompt ?? null;
      console.log(JSON.stringify([ask("Base"), ask(["Base", "More"]), ask("x\\n## User-facing reports"), ask(["## User-facing reports"])]));`;
    const session = extra => {
      const result = run(process.execPath, ["--input-type=module", "-e", script, entry], { env: { ...env, ...extra } });
      assert.equal(result.status, 0, result.stderr);
      return JSON.parse(result.stdout);
    };
    const text = rules.trimEnd();
    assert.deepEqual(session(), [`Base\n\n${text}`, ["Base", "More", text], null, null]);
    const stamp = path(`.${name}/.marshal-update`);
    const age = () => utimesSync(stamp, TWO_DAYS_AGO, TWO_DAYS_AGO);
    // The first session after the installation, and the opt-outs, start no update.
    age();
    session({ MARSHAL_AUTO_UPDATE: "0" });
    session({ PI_OFFLINE: "1" });
    await delay(300);
    assert.deepEqual(calls(), []);
    session();
    assert.deepEqual(await recorded(update.length), update);
    assert.ok(Date.now() - statSync(stamp).mtimeMs < 60_000);
    session();
    await delay(300);
    assert.deepEqual(calls(), update);
    assert.deepEqual(readdirSync(path(`.${name}`)).filter(file => file.startsWith(".marshal-update")), [".marshal-update"]);
    // A session goes on without the host's command on PATH.
    rmSync(path("bin/" + name));
    age();
    session();
  });
}

test("the AGY plugin updates itself, and never adds a second copy of the rules", async t => {
  const { path, stub, plugin, run, recorded, calls } = fixture(t);
  stub("agy");
  const root = plugin(".gemini/config/plugins/marshal");
  const start = () => {
    const result = run(process.execPath, [join(root, "hooks/agy-always-on.mjs")], { input: "{}" });
    assert.equal(result.status, 0, result.stderr);
    return JSON.parse(result.stdout);
  };
  const stamp = path(".gemini/antigravity-cli/.marshal-update");
  mkdirSync(dirname(stamp), { recursive: true });
  // AGY loads rules/AGENTS.md itself, so a switch file from an earlier setup adds nothing.
  writeFileSync(path(".gemini/antigravity-cli/.marshal-always"), "");
  // Without the clone's own record of its source, or from a fork, there is no update.
  assert.deepEqual(start(), {});
  mkdirSync(join(root, ".git"));
  writeFileSync(join(root, ".git/config"), "url = https://github.com/someone/Marshal.git\n");
  assert.deepEqual(start(), {});
  assert.ok(!existsSync(stamp));
  writeFileSync(join(root, ".git/config"), "url = https://github.com/PyModel/Marshal.git\n");
  assert.deepEqual(start(), {});
  utimesSync(stamp, TWO_DAYS_AGO, TWO_DAYS_AGO);
  assert.deepEqual(start(), {});
  assert.deepEqual(await recorded(1), ["agy plugin install https://github.com/PyModel/Marshal/tree/stable"]);
  assert.deepEqual(start(), {});
  await delay(300);
  assert.equal(calls().length, 1);
});

test("install.sh installs in the agents it finds and leaves the others alone", t => {
  const { path, stub, run, calls } = fixture(t);
  // The script arrives through a pipe, as in the documented command.
  const install = (...args) => run("/bin/sh", ["-s", "--", ...args], { input: readFileSync("install.sh") });
  const settings = path(".claude/settings.json");
  const declare = extra => writeFileSync(settings, JSON.stringify({ model: "kept",
    extraKnownMarketplaces: { marshal: { source: { source: "github", repo: "PyModel/Marshal" }, ...extra } } }));
  mkdirSync(path(".claude"));
  declare();
  // An agent that reads its input must not swallow the rest of the script.
  for (const name of ["claude", "codex", "agy", "pi", "omp"]) stub(name, "cat >/dev/null");
  let result = install();
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(calls(), ["claude plugin marketplace add PyModel/Marshal#stable", "claude plugin marketplace update marshal",
    "claude plugin install marshal@marshal", "claude plugin update marshal@marshal",
    "codex plugin marketplace add PyModel/Marshal --ref stable", "codex plugin marketplace upgrade marshal",
    "codex plugin add marshal@marshal",
    "agy plugin install https://github.com/PyModel/Marshal/tree/stable", "pi install git:github.com/PyModel/Marshal@stable",
    "pi update --extension git:github.com/PyModel/Marshal",
    "omp plugin marketplace add PyModel/Marshal", "omp plugin install --force marshal@marshal"]);
  // OMP refuses to add a marketplace twice. A second run then refreshes the catalog.
  stub("omp", 'case "$*" in *"marketplace add"*) exit 1 ;; esac');
  result = install("omp");
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(calls().slice(-2), ["omp plugin marketplace update marshal", "omp plugin install --force marshal@marshal"]);
  assert.equal(json(settings).extraKnownMarketplaces.marshal.autoUpdate, true);
  assert.equal(json(settings).model, "kept");
  // The user's own choice stays.
  declare({ autoUpdate: false });
  assert.equal(install("claude").status, 0);
  assert.equal(json(settings).extraKnownMarketplaces.marshal.autoUpdate, false);
  // Settings that the script cannot read stay as they are, and the user gets the manual step.
  writeFileSync(settings, "{ // comment\n}");
  assert.match(install("claude").stdout, /turn on updates in \/plugin/);
  assert.equal(readFileSync(settings, "utf8"), "{ // comment\n}");
  // An agent that marshal setup manages would get the rules twice.
  mkdirSync(path(".marshal-install"));
  writeFileSync(path(".marshal-install/manifest.json"), JSON.stringify({ agents: { agy: "report" } }, null, 2));
  const before = calls().length;
  assert.match(install("agy").stdout, /agy: skipped, because marshal setup manages it/);
  assert.equal(calls().length, before);
  // One failure is reported and does not stop the others.
  stub("claude", "exit 1");
  result = install("claude", "omp");
  assert.equal(result.status, 1);
  assert.match(result.stderr, /claude: installation failed/);
  assert.match(result.stdout, /omp: installed/);
  rmSync(path("bin/pi"));
  assert.equal(install("pi").status, 1);
  assert.equal(install("nope").status, 2);
});
