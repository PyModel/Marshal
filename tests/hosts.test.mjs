import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, existsSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { spawnSync } from "node:child_process";

const binary = resolve("target/release/marshal");
const skill = readFileSync("skills/marshal-report/SKILL.md", "utf8");
const hosts = [".codex/AGENTS.md", ".claude/CLAUDE.md", ".pi/agent/AGENTS.md",
  ".omp/agent/AGENTS.md", ".config/opencode/AGENTS.md"];
const plugin = ".gemini/config/plugins/marshal";
const hook = plugin + "/hooks/agy-always-on.mjs";

function fixture(t) {
  const home = mkdtempSync(join(tmpdir(), "marshal hosts-"));
  t.after(() => rmSync(home, {recursive: true, force: true}));
  const path = file => join(home, file);
  const env = {HOME:home, PATH:home + ":/usr/bin:/bin", LANG:"C"};
  function run(args, success=true) {
    const result = spawnSync(binary, ["setup", ...args], {cwd:home,env,encoding:"utf8",timeout:10000});
    assert.ifError(result.error);
    if (success) assert.equal(result.status, 0, result.stderr);
    else assert.notEqual(result.status, 0);
    return result;
  }
  function inject() {
    const result = spawnSync(process.execPath,[path(hook)],{cwd:home,env,encoding:"utf8",input:"{}"});
    assert.equal(result.status,0,result.stderr);
    return JSON.parse(result.stdout);
  }
  function stub(name,script) {
    writeFileSync(path(name),"#!/bin/sh\n"+script+"\n",{mode:0o700});
  }
  return {path,run,inject,stub};
}

test("enable six hosts, refresh, preserve user instructions and uninstall", t=>{
  const {path,run,inject,stub} = fixture(t);
  mkdirSync(path(".codex"));
  const original = "Local rules\r\nKeep me.";
  writeFileSync(path(hosts[0]),original);
  run(["--offline","--preview"]);
  assert.ok(!existsSync(path(hook)));
  run(["--offline"]);
  assert.match(inject().injectSteps[0].systemMessage.systemMessage,/User-facing reports/);
  assert.match(run(["--offline"]).stdout,/current/);
  for (const file of hosts) {
    const content = readFileSync(path(file),"utf8");
    assert.equal(content.split("## User-facing reports").length,2);
    assert.ok(!content.includes("name: marshal-report"));
    assert.equal(readFileSync(join(path(file),"../skills/marshal-report/SKILL.md"),"utf8"),skill);
  }
  stub("curl",'exit 22');
  run(["--refresh"],false);
  stub("curl",'echo "<html>bad response</html>"');
  run(["--refresh"],false);
  const updated = skill.replace("### Never","New report rule.\n\n### Never");
  writeFileSync(path("next"),updated);
  stub("curl",'cat "$HOME/next"');
  run(["--refresh"]);
  assert.match(inject().injectSteps[0].systemMessage.systemMessage,/New report rule/);
  for (const file of hosts) assert.match(readFileSync(path(file),"utf8"),/New report rule/);
  run(["--uninstall"]);
  run(["--uninstall"]);
  assert.equal(readFileSync(path(hosts[0]),"utf8"),original);
  for (const file of [...hosts.slice(1),hook]) assert.ok(!existsSync(path(file)));
});

test("concise is the default mode, and verbose lasts through a refresh", t=>{
  const {path,run,inject,stub} = fixture(t);
  const mode = () => inject().injectSteps[0].systemMessage.systemMessage.match(/Default mode: (\w+)\./)[1];
  const manifest = () => JSON.parse(readFileSync(path(".marshal-install/manifest.json"),"utf8"));
  // The first installation names the mode and how to change it.
  assert.match(run(["--offline"]).stdout,/Reply mode: concise\. Change it with marshal setup --mode verbose/);
  assert.equal(mode(),"concise");
  assert.equal(manifest().reply_mode,undefined);
  // A concise session loads the short rules and reads the rest on demand.
  const loaded = () => [inject().injectSteps[0].systemMessage.systemMessage, ...hosts.map(file=>readFileSync(path(file),"utf8"))];
  for (const text of loaded()) {
    assert.match(text,/marshal report --instructions/);
    assert.doesNotMatch(text,/## On-demand rules|### Structured reports|### Verbose replies in full/);
  }
  assert.match(readFileSync(path(".codex/skills/marshal-report/SKILL.md"),"utf8"),/### Verbose replies in full/);
  assert.doesNotMatch(run(["--offline"]).stdout,/Reply mode/);
  assert.match(run(["--offline","--mode","verbose"]).stdout,/Reply mode: verbose\. Change it with marshal setup --mode concise/);
  assert.equal(mode(),"verbose");
  assert.equal(manifest().reply_mode,"verbose");
  // A verbose default loads the verbose rules in every session.
  for (const text of loaded()) assert.match(text,/### Verbose replies in full/);
  for (const file of hosts) {
    const content = readFileSync(path(file),"utf8");
    assert.match(content,/\nDefault mode: verbose\.\n/);
    assert.doesNotMatch(content,/Default mode: concise/);
  }
  // Setup without the option, and a refresh, keep the chosen mode.
  assert.match(run(["--offline"]).stdout,/current/);
  writeFileSync(path("next"),skill+"\nNew report rule.\n");
  stub("curl",'cat "$HOME/next"');
  run(["--refresh"]);
  assert.equal(mode(),"verbose");
  assert.match(readFileSync(path(hosts[0]),"utf8"),/New report rule/);
  // Rules that predate the modes still refresh. They are concise.
  writeFileSync(path("next"),skill.replace("\nDefault mode: concise.\n","\n"));
  run(["--refresh"]);
  assert.doesNotMatch(readFileSync(path(hosts[0]),"utf8"),/Default mode/);
  // Published rules that select verbose themselves, or name the mode twice, are refused.
  const kept = readFileSync(path(hosts[0]),"utf8");
  for (const bad of [skill.replace("Default mode: concise.","Default mode: verbose."),
    skill+"\nDefault mode: concise.\n"]) {
    writeFileSync(path("next"),bad);
    run(["--refresh"],false);
    assert.equal(readFileSync(path(hosts[0]),"utf8"),kept);
  }
  // Setup asks curl to retry a transient failure.
  stub("curl",'echo "$*" > "$HOME/curl-args"; cat "$HOME/next"');
  writeFileSync(path("next"),skill);
  run(["--refresh"]);
  assert.match(readFileSync(path("curl-args"),"utf8"),/--retry 2 --retry-delay 2 --retry-max-time 90/);
  assert.equal(mode(),"verbose");
  // A manifest that names concise explicitly is valid.
  const file = path(".marshal-install/manifest.json");
  writeFileSync(file,readFileSync(file,"utf8").replace('"reply_mode": "verbose"','"reply_mode": "loud"'));
  run(["--offline"],false);
  writeFileSync(file,readFileSync(file,"utf8").replace('"reply_mode": "loud"','"reply_mode": "verbose"'));
  // The bundled rules bring the mode back.
  run(["--offline"]);
  assert.equal(mode(),"verbose");
  // A mode change alone does not turn on daily updates for an offline installation.
  run(["--mode","concise"]);
  for (const unit of ["Library/LaunchAgents/io.github.pymodel.marshal.plist",
    ".config/systemd/user/marshal-report.service"]) assert.ok(!existsSync(path(unit)));
  assert.equal(mode(),"concise");
  assert.equal(manifest().reply_mode,undefined);
  run(["--mode","loud"],false);
  run(["--refresh","--mode","verbose"],false);
  run(["--uninstall"]);
  assert.ok(!existsSync(path(".marshal-install/manifest.json")));
});

test("conflicts and drift stop all changes", t=>{
  const {path,run}=fixture(t);
  symlinkSync(path("outside"),path(".omp"));
  run(["--offline"],false);
  assert.ok(!existsSync(path(hook)));
  rmSync(path(".omp"));
  run(["--offline"]);
  writeFileSync(path(hosts[3]),"manual edit");
  run(["--uninstall"],false);
  assert.ok(existsSync(path(hook)));
  assert.equal(readFileSync(path(hosts[3]),"utf8"),"manual edit");
});

test("default daily scheduler uses the same binary and rolls back on failure", t=>{
  const {path,run,stub}=fixture(t);
  const mac = process.platform === "darwin";
  const scheduler = mac ? "launchctl" : "systemctl";
  const unit = path(mac ? "Library/LaunchAgents/io.github.pymodel.marshal.plist" :
    ".config/systemd/user/marshal-report.service");
  stub(scheduler,"exit 1");
  run([],false);
  assert.ok(!existsSync(path(hook)));
  assert.ok(!existsSync(unit));
  stub(scheduler,'echo "$*" >> "$HOME/calls"');
  run([]);
  if (mac) {
    const lint = spawnSync("/usr/bin/plutil", ["-lint", unit], {encoding: "utf8"});
    assert.equal(lint.status, 0, lint.stdout);
  } else {
    const timer = path(".config/systemd/user/marshal-report.timer");
    assert.match(readFileSync(timer, "utf8"), /OnCalendar=daily/);
    assert.match(readFileSync(timer, "utf8"), /Persistent=true/);
  }
  assert.ok(readFileSync(unit,"utf8").includes(binary));
  assert.match(readFileSync(unit,"utf8"),/--refresh/);
  run(["--uninstall"]);
  const calls=readFileSync(path("calls"),"utf8");
  assert.match(calls,mac?/bootstrap/:/enable --now/);
  assert.match(calls,mac?/bootout/:/disable --now/);
  assert.ok(!existsSync(unit));
});

test("setup installs for the chosen agents only, and changes the set on request", t=>{
  const {path,run}=fixture(t);
  const agents = () => Object.keys(JSON.parse(readFileSync(path(".marshal-install/manifest.json"),"utf8")).agents).sort();
  const first = run(["--offline","--hosts","codex,claude"]);
  assert.match(first.stdout,/Start a new agent session/);
  assert.deepEqual(agents(),["claude","codex"]);
  assert.ok(existsSync(path(hosts[0])) && existsSync(path(hosts[1])));
  assert.ok(!existsSync(path(hook)) && !existsSync(path(hosts[2])));
  // Setup without the option keeps the chosen set.
  assert.match(run(["--offline"]).stdout,/current/);
  assert.deepEqual(agents(),["claude","codex"]);
  // The option names the whole set: Codex goes, Pi and AGY come.
  run(["--offline","--hosts","claude,pi,agy"]);
  assert.deepEqual(agents(),["agy","claude","pi"]);
  assert.ok(!existsSync(path(hosts[0])) && existsSync(path(hosts[2])) && existsSync(path(hook)));
  // Uninstall can name one agent and keeps the rest.
  run(["--uninstall","--hosts","pi"]);
  assert.deepEqual(agents(),["agy","claude"]);
  assert.ok(!existsSync(path(hosts[2])) && existsSync(path(hosts[1])));
  run(["--hosts","nope"],false);
  run(["--uninstall"]);
  assert.ok(!existsSync(path(".marshal-install/manifest.json")));
  assert.ok(!existsSync(path(hosts[1])) && !existsSync(path(hook)));
});

test("deleting the AGY switch file turns the rules off and never blocks setup", t=>{
  const {path,run,inject}=fixture(t);
  const flag = path(".gemini/antigravity-cli/.marshal-always");
  run(["--offline"]);
  assert.ok(inject().injectSteps);
  rmSync(flag);
  assert.deepEqual(inject(),{});
  // A later setup run succeeds and leaves the rules off.
  run(["--offline"]);
  run(["--offline","--mode","verbose"]);
  assert.ok(!existsSync(flag));
  assert.deepEqual(inject(),{});
  // The user turns them on again by creating the file.
  writeFileSync(flag,"");
  assert.match(inject().injectSteps[0].systemMessage.systemMessage,/Default mode: verbose\./);
  rmSync(flag);
  run(["--uninstall"]);
  assert.ok(!existsSync(path(".marshal-install/manifest.json")));
  assert.ok(!existsSync(path(hook)));
});

test("a variable that names the standard location is no conflict, and a conflict names its remedy", t=>{
  const {path,run}=fixture(t);
  const setup = (args,env) => spawnSync(binary,["setup",...args],{cwd:path(""),encoding:"utf8",timeout:10000,
    env:{HOME:path(""),PATH:"/usr/bin:/bin",LANG:"C",...env}});
  const standard = setup(["--offline","--preview"],{XDG_CONFIG_HOME:path(".config"),CODEX_HOME:path(".codex")});
  assert.equal(standard.status,0,standard.stderr);
  const custom = setup(["--offline","--preview"],{CODEX_HOME:path("elsewhere")});
  assert.notEqual(custom.status,0);
  assert.match(custom.stderr,/Custom location for codex: CODEX_HOME\..*--hosts/);
  const without = setup(["--offline","--preview","--hosts","claude,pi"],{CODEX_HOME:path("elsewhere")});
  assert.equal(without.status,0,without.stderr);
  // Another Marshal profile on an agent stops setup for it, with the command that removes it.
  run(["--offline","--hosts","claude"]);
  const file = path(".marshal-install/manifest.json");
  const manifest = JSON.parse(readFileSync(file,"utf8"));
  manifest.agents.codex = "always-on";
  writeFileSync(file,JSON.stringify(manifest));
  const conflict = run(["--offline","--hosts","claude,codex"],false);
  assert.match(conflict.stderr,/manage-install uninstall --agent codex --user --apply/);
  // The agents that setup manages are unaffected.
  assert.match(run(["--offline"]).stdout,/current/);
});
