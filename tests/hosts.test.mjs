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
  const updated = skill+"\nNew report rule.\n";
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
