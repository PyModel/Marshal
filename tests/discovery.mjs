// Local smoke test. Use empty host homes, ask for skill lists, never send a model prompt.
import { strict as assert } from "node:assert";
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const home = mkdtempSync(join(tmpdir(), "marshal-discovery-"));
const env = {
  HOME: home,
  PATH: process.env.PATH,
  SHELL: "/bin/sh",
  TERM: "xterm-256color",
  LANG: "en_US.UTF-8",
  OPENCODE_DISABLE_AUTOUPDATE: "1",
  OPENCODE_DISABLE_MODELS_FETCH: "1",
  CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
  DISABLE_AUTOUPDATER: "1",
};
function run(name, args) {
  const result = spawnSync(name, args, { env, cwd: home, input: "", encoding: "utf8", timeout: 15000 });
  assert.ifError(result.error);
  assert.equal(result.status, 0, name + " " + result.stderr.slice(-240));
  return result.stdout;
}
async function discover(name,args,messages) {
  const child = spawn(name,args,{env,cwd:home,stdio:["pipe","pipe","ignore"]});
  const done = new Promise((resolve,reject)=>{
    child.once("error",reject);
    child.once("close",resolve);
  });
  let response="";
  child.stdout.on("data", chunk=>{response+=chunk;});
  child.stdin.on("error",()=>child.kill());
  try {
    for (const message of messages) {
      child.stdin.write(JSON.stringify(message)+"\n");
      await delay(250);
    }
    for (let i=0;i<50 && child.exitCode===null && !response.includes("marshal-report");i++) await delay(150);
    check(name,response);
  } finally {
    child.stdin.end();
    const timeout=setTimeout(()=>child.kill(),1200);
    try {await done;} finally {clearTimeout(timeout);}
  }
}
function check(name, response) {
  assert.ok(response.includes("marshal-report"), name + " did not discover marshal-report");
  console.log("PASS", name);
}
const socket = join(home, "private.sock");
const tmux = (...args) => run("tmux", ["-S", socket, ...args]);
async function openCode() {
  tmux("-f", "/dev/null", "new-session", "-d", "-x", "120", "-y", "42", "-s", "discovery",
    "opencode", "--standalone");
  let screen = "";
  for (let attempt=0;attempt<50;attempt++) {
    await delay(200);
    screen = tmux("capture-pane","-pt","discovery");
    if (attempt===10) tmux("send-keys","-t","discovery","-l","/skills");
    if (attempt===16 && !screen.includes("marshal-report")) tmux("send-keys","-t","discovery","Enter");
    if (screen.includes("marshal-report")) break;
  }
  check("opencode", screen);
}

try {
  run(resolve("target/release/marshal"), ["setup", "--offline"]);
  const checks = [
    openCode(),
    discover("codex", ["app-server"], [
    {method:"initialize", id:1, params:{clientInfo:{name:"marshal",version:"1"}}},
    {method:"initialized"},
    {method:"skills/list", id:2, params:{cwds:[home], forceReload:true}},
  ]),
    discover("claude", ["-p", "--input-format", "stream-json", "--output-format",
    "stream-json", "--verbose"], [{type:"control_request", request_id:"1", request:{subtype:"initialize"}}])];
  for (const name of ["pi", "omp"]) {
    const args = ["--offline", "--mode", "rpc", "--no-session"];
    if (name === "omp") args.push("--model", "anthropic/claude-sonnet-4-5");
    checks.push(discover(name, args, [{id:"check",type:"get_commands"}]));
  }
  // Finish every probe before removing the shared fixture, including on failures.
  const results = await Promise.allSettled(checks);
  const failures = results.filter(result => result.status === "rejected");
  if (failures.length) throw new AggregateError(failures.map(f => f.reason), "CLI discovery failed");
} finally {
  spawnSync("tmux",["-S",socket,"kill-server"],{env,cwd:home});
  rmSync(home,{recursive:true,force:true});
}
