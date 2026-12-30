import { after, test } from "node:test";
import assert from "node:assert/strict";
import { execFile, spawn, spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const plugin = resolve(dirname(fileURLToPath(import.meta.url)), "../plugins/marshal");
const scratch = mkdtempSync(join(tmpdir(), "marshal legacy-"));
after(() => rmSync(scratch, { recursive: true, force: true }));
let counter = 0;
const tempDir = () => {
  const dir = join(scratch, String(counter++));
  mkdirSync(dir);
  return dir;
};
const flag = (dir) => {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, ".marshal-always"), "");
  return dir;
};
const importPlugin = (file) => import(pathToFileURL(join(plugin, file)).href);

const { classifyModeMessage, createSessionModes } = await importPlugin("hooks/mode-phrases.mjs");

const PHRASES = [
  ["stop adhd mode", "stop"],
  ["Stop ADHD mode.", "stop"],
  ["stop adhd mode please", "stop"],
  ["please stop adhd mode", "stop"],
  ["stop adhd mode now", "stop"],
  ["ok, stop  ADHD mode now, thanks!", "stop"],
  ["turn off adhd mode", "stop"],
  ["ADHD mode off", "stop"],
  ["normal mode", "stop"],
  ["\u201cnormal mode\u201d", "stop"],
  ["\u2018stop adhd mode\u2019.", "stop"],
  ['"normal mode!"', "stop"],
  ["'stop adhd mode'.", "stop"],
  ["`stop adhd mode`!", "stop"],
  ["/marshal off", "stop"],
  ["normal mode, and list files", "stop-then-task"],
  ["stop adhd mode, and list the files in src", "stop-then-task"],
  ["Stop ADHD mode and list the files", "stop-then-task"],
  ["stop adhd mode then list the files", "stop-then-task"],
  ["stop adhd mode\nlist the files", "stop-then-task"],
  ["please stop adhd mode now. List the files", "stop-then-task"],
  ["stop adhd mode \u2014 list the files", "stop-then-task"],
  ["/marshal", "start"],
  ["/marshal:marshal fix the build", "start"],
  ["$marshal", "start"],
  ["ADHD mode on.", "start"],
  [
    "<command-message>marshal:marshal</command-message>\n<command-name>/marshal:marshal</command-name>",
    "start",
  ],
  ["what does stop adhd mode do?", null],
  ["explain normal mode in vim", null],
  ["how do I get vim back to normal mode?", null],
  ["normal mode?", null],
  ["normal modes are fun", null],
  ["stop adhd mode android app from crashing", null],
  ['where is "stop adhd mode" handled?', null],
  ['"stop adhd mode" and "normal mode" are the phrases', null],
  ["Thanks. Stop ADHD mode.", null],
  ["/marshal-report", null],
];

// ---------------------------------------------------------------- D1, D5: hooks

const onPath = (name) =>
  !spawnSync(name, [name === "sh" ? "-c" : "-v", ":"], { stdio: "ignore" }).error;
const runtimes = [["node", [process.execPath], "always-on.mjs"]];
if (process.platform !== "win32" && onPath("sh")) runtimes.push(["sh", ["sh"], "always-on.sh"]);
if (onPath("pwsh")) {
  runtimes.push(["pwsh", ["pwsh", "-NoProfile", "-NonInteractive", "-File"], "always-on.ps1"]);
}

function hookEnv(extra) {
  const home = tempDir();
  return {
    HOME: home,
    USERPROFILE: home,
    PATH: [dirname(process.execPath), process.env.PATH].join(delimiter),
    SystemRoot: process.env.SystemRoot ?? "",
    ...extra,
  };
}

function runHook([, command, script], input, env, root = plugin) {
  const [exe, ...args] = command;
  return new Promise((resolve, reject) => {
    const child = execFile(exe, [...args, join(root, "hooks", script)], {
      env,
      encoding: "utf8",
      timeout: 30000,
    }, (error, stdout, stderr) => {
      if (error) return reject(error);
      if (stderr) return reject(new Error(stderr));
      resolve(stdout);
    });
    child.stdin.on("error", reject);
    child.stdin.end(input);
  });
}

// Each case has its own home. Bound concurrent process starts on smaller CI runners.
async function checkCases(cases, check) {
  for (let i = 0; i < cases.length; i += 4) {
    const results = await Promise.allSettled(cases.slice(i, i + 4).map(check));
    const failure = results.find(result => result.status === "rejected");
    if (failure) throw failure.reason;
  }
}

const claudeUser = (content, extra = {}) => ({
  type: "user",
  isSidechain: false,
  message: { role: "user", content },
  ...extra,
});
const assistant = (text) => ({
  type: "assistant",
  message: { role: "assistant", content: [{ type: "text", text }] },
});

function transcript(records) {
  const file = join(tempDir(), "session.jsonl");
  writeFileSync(file, records.map((r) => (typeof r === "string" ? r : JSON.stringify(r)) + "\n").join(""));
  return file;
}
const payload = (source, transcript_path) =>
  JSON.stringify({ session_id: "s1", hook_event_name: "SessionStart", source, transcript_path });

for (const runtime of runtimes) {
  const [name] = runtime;
  const env = () => hookEnv({ CLAUDE_CONFIG_DIR: flag(tempDir()) });

  test(`D1 ${name}: compact and resume stay silent after a stop phrase`, async () => {
    const stopped = transcript([claudeUser("hi"), claudeUser("Stop ADHD mode."), assistant("Done.")]);
    await checkCases(["compact", "resume"], async (source) => {
      assert.equal(await runHook(runtime, payload(source, stopped), env()), "");
    });
    await checkCases(["startup", "clear", "new"], async (source) => {
      assert.match(await runHook(runtime, payload(source, stopped), env()), /^ADHD MODE ACTIVE \(always-on\)/);
    });
  });

  test(`D1 ${name}: only the user's latest switch counts`, async () => {
    const stop = claudeUser("stop adhd mode");
    const cases = [
      [[stop, claudeUser("/marshal")], true],
      [[stop, claudeUser("<command-message>marshal</command-message>\n<command-name>/marshal:marshal</command-name>")], true],
      [[claudeUser("/marshal"), stop, claudeUser("go on")], false],
      [[claudeUser([{ type: "text", text: "normal mode, and list files" }])], false],
      [["not json", stop], false],
      [[{ type: "attachment", attachment: { type: "queued_command", prompt: "normal mode" } }], false],
      [[{ type: "response_item", payload: { type: "message", role: "user", content: [{ type: "input_text", text: "normal mode" }] } }], false],
      [[assistant("stop adhd mode")], true],
      [[claudeUser("stop adhd mode", { isMeta: true })], true],
      [[claudeUser("stop adhd mode", { isSidechain: true })], true],
      [[claudeUser([{ type: "tool_result", content: "normal mode" }])], true],
      [[claudeUser('The file says {"content":"stop adhd mode"}')], true],
    ];
    await checkCases(cases, async ([records, injects]) => {
      const output = await runHook(runtime, payload("compact", transcript(records)), env());
      assert.equal(output.startsWith("ADHD MODE ACTIVE"), injects, JSON.stringify(records));
    });
  });

  test(`D1 ${name}: the transcript check agrees with the shared phrase table`, async () => {
    if (name === "pwsh") {
      // PowerShell starts slowly, so classify every phrase in one process.
      const source = readFileSync(join(plugin, "hooks/always-on.ps1"), "utf8");
      const matcher = source.match(/^function Get-ModeSwitch[^]*?^}$/m)[0];
      const phrases = Buffer.from(JSON.stringify(PHRASES.map(([text]) => text))).toString("base64");
      const script = `${matcher}
$json = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('${phrases}'))
foreach ($text in ($json | ConvertFrom-Json)) { "$(Get-ModeSwitch $text)" }`;
      const result = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-Command", script], {
        env: hookEnv({}),
        encoding: "utf8",
      });
      assert.equal(result.stderr, "");
      const actual = result.stdout.split(/\r?\n/);
      PHRASES.forEach(([text, kind], index) => {
        const expected = kind === null ? "" : kind === "start" ? "False" : "True";
        assert.equal(actual[index], expected, text);
      });
      return;
    }
    await checkCases(PHRASES, async ([text, kind]) => {
      const before = kind === "start" ? [claudeUser("normal mode")] : [];
      const output = await runHook(runtime, payload("resume", transcript([...before, claudeUser(text)])), env());
      assert.equal(output === "", Boolean(kind?.startsWith("stop")), text);
    });
  });

  test(`D1 ${name}: bad input and unreadable transcripts inject as before`, async () => {
    const inputs = ["", "{", "null", "[]", payload("compact"), payload("compact", "/no/such/file"), payload("resume", tempDir())];
    await checkCases(inputs, async (input) => {
      assert.match(await runHook(runtime, input, env()), /^ADHD MODE ACTIVE/, input);
    });
  });

  test(`D1 ${name}: a stdin that stays open does not block`, async () => {
    for (const [input, silent] of [
      [null, false],
      [payload("compact", transcript([claudeUser("stop adhd mode")])), true],
    ]) {
      const [exe, ...args] = runtime[1];
      const child = spawn(exe, [...args, join(plugin, "hooks", runtime[2])], { env: env() });
      const kill = setTimeout(() => child.kill("SIGKILL"), 20000);
      let output = "";
      child.stdout.on("data", (chunk) => (output += chunk));
      if (input) child.stdin.write(input);
      const code = await new Promise((done) => child.on("close", done));
      clearTimeout(kill);
      child.stdin.destroy();
      assert.equal(code, 0);
      assert.equal(output === "", silent);
    }
  });

  test(`D1 ${name}: only the end of a huge transcript is read`, async () => {
    const filler = JSON.stringify(assistant("x".repeat(1024 * 1024)));
    const stop = JSON.stringify(claudeUser("stop adhd mode"));
    const near = transcript([...Array(20).fill(filler), stop, filler]);
    assert.equal(await runHook(runtime, payload("compact", near), env()), "");
    const far = transcript([stop, ...Array(20).fill(filler)]);
    assert.match(await runHook(runtime, payload("compact", far), env()), /^ADHD MODE ACTIVE/);
  });

  test(`D5 ${name}: CODEX_HOME comes first and the Claude locations still work`, async () => {
    const codex = flag(tempDir());
    const claude = flag(tempDir());
    const roots = { PLUGIN_ROOT: plugin, CLAUDE_PLUGIN_ROOT: plugin };
    const run = (extra) => runHook(runtime, payload("startup"), hookEnv({ ...roots, ...extra }));
    assert.ok((await run({ CODEX_HOME: codex })).includes(`delete ${join(codex, ".marshal-always")} `));
    assert.ok((await run({ CODEX_HOME: codex, CLAUDE_CONFIG_DIR: claude })).includes(join(codex, ".marshal-always")));
    assert.ok((await run({ CODEX_HOME: tempDir(), CLAUDE_CONFIG_DIR: claude })).includes(join(claude, ".marshal-always")));
    assert.equal(await run({ CODEX_HOME: tempDir() }), "");
  });

  test(`D5 ${name}: a plugin installed under .codex uses ~/.codex by default`, async (t) => {
    if (name === "pwsh") return t.skip(".NET may take the profile folder from the OS, not from HOME");
    const env = hookEnv({ PLUGIN_ROOT: "set" });
    const root = join(env.HOME, ".codex", "plugins", "cache", "marshal");
    for (const dir of ["hooks", "skills"]) cpSync(join(plugin, dir), join(root, dir), { recursive: true });
    assert.equal(await runHook(runtime, "{}", env, root), "");
    flag(join(env.HOME, ".codex"));
    assert.ok((await runHook(runtime, "{}", env, root)).includes(join(env.HOME, ".codex", ".marshal-always")));
  });
}

// ------------------------------------------------- D1: OpenCode and MiMo plugins

const configHome = tempDir();
flag(join(configHome, "opencode"));
flag(join(configHome, "mimocode"));
process.env.XDG_CONFIG_HOME = configHome;
delete process.env.MIMOCODE_HOME;

for (const [name, file] of [
  ["OpenCode V1", ".opencode/plugins/marshal.js"],
  ["MiMo", ".mimocode/plugins/marshal.mjs"],
]) {
  test(`D1 ${name}: a stop phrase ends injection for that session only`, async () => {
    const hooks = await (await importPlugin(file)).default.server();
    const say = (sessionID, text, extra) =>
      hooks["chat.message"]({ sessionID }, { message: {}, parts: [{ type: "text", text, ...extra }] });
    const injects = async (input) => {
      const output = { system: ["base"] };
      await hooks["experimental.chat.system.transform"](input, output);
      return output.system[0].includes("ADHD MODE ACTIVE");
    };
    assert.ok(await injects({ sessionID: "a" }));
    await say("a", "stop adhd mode", { synthetic: true });
    assert.ok(await injects({ sessionID: "a" }));
    await say("a", "Stop ADHD mode.");
    assert.ok(!(await injects({ sessionID: "a" })));
    await say("a", "list the files");
    assert.ok(!(await injects({ sessionID: "a" })));
    assert.ok(await injects({ sessionID: "b" }));
    assert.ok(await injects({}));
    await say("a", "adhd mode on");
    assert.ok(await injects({ sessionID: "a" }));
    await say("a", "normal mode, and list files");
    assert.ok(!(await injects({ sessionID: "a" })));
    await hooks["command.execute.before"]({ command: "other", sessionID: "a", arguments: "" }, { parts: [] });
    assert.ok(!(await injects({ sessionID: "a" })));
    await hooks["command.execute.before"]({ command: "marshal", sessionID: "a", arguments: "" }, { parts: [] });
    assert.ok(await injects({ sessionID: "a" }));
  });
}

async function openCodeV2({ promptHook = true } = {}) {
  const hooks = new Map();
  const commands = [];
  const { default: definition } = await importPlugin(".opencode/plugins/marshal.js");
  await definition.setup({
    permission: { assert: async () => {} },
    skill: { transform: async () => {} },
    command: {
      list: async () => ({ data: [] }),
      transform: async (edit) => edit({ add: (command) => commands.push(command) }),
    },
    session: {
      hook: async (name, handler) => {
        if (name === "prompt" && !promptHook) throw new Error("unknown hook");
        hooks.set(name, handler);
      },
      prompt: async (input) => hooks.get("prompt")?.({ sessionID: input.sessionID, prompt: { text: input.text } }),
    },
  });
  return {
    command: commands[0],
    say: (sessionID, text) => hooks.get("prompt")({ sessionID, prompt: { text } }),
    injects: (sessionID, messages = []) => {
      const event = { sessionID, messages, system: [] };
      hooks.get("context")(event);
      return event.system.length === 1;
    },
  };
}

test("D1 OpenCode V2: a stop phrase ends injection until /marshal", async () => {
  const host = await openCodeV2();
  assert.ok(host.injects("a"));
  await host.say("a", "normal mode");
  assert.ok(!host.injects("a"));
  assert.ok(host.injects("b"));
  await host.command.execute({ sessionID: "a", prompt: { text: "" }, delivery: "steer" });
  assert.ok(host.injects("a"));
});

test("D1 OpenCode V2: message history restores the switch", async () => {
  const user = (text) => ({ role: "user", content: [{ type: "text", text }] });
  const stop = user("stop adhd mode");
  const reactivated = user("Apply these marshal rules for the rest of this session.\n\nrules");
  for (const promptHook of [true, false]) {
    const host = await openCodeV2({ promptHook });
    assert.ok(!host.injects("a", [stop, { role: "assistant", content: [{ type: "text", text: "adhd mode on" }] }]));
    assert.ok(host.injects("b", [stop, reactivated]));
    assert.ok(!host.injects("a", []), "a compacted history keeps the switch");
  }
});

test("D1 session switches are bounded", () => {
  const modes = createSessionModes(2);
  for (const id of ["a", "b", "c"]) modes.observe(id, "normal mode");
  assert.deepEqual(["a", "b", "c"].map(modes.get), [undefined, false, false]);
});

// ----------------------------------------------------------- D2-D4: Pi extension

const agentDir = tempDir();
const piStub =
  "data:text/javascript," +
  encodeURIComponent(`export const getAgentDir = () => ${JSON.stringify(agentDir)};`);
registerHooks({
  resolve(specifier, context, next) {
    if (specifier === "@earendil-works/pi-coding-agent") return { url: piStub, shortCircuit: true };
    // Pi's loader resolves "./context-compat" without an extension; Node does not.
    if (specifier === "./context-compat") return next(`${specifier}.ts`, context);
    return next(specifier, context);
  },
});
const { default: extension } = await importPlugin("extensions/marshal.ts");

// A Pi session: while `streaming`, sent messages wait in a queue, as in Pi's
// AgentSession.sendCustomMessage. `compact` drops the earlier messages from the
// context but not from the branch.
function piSession({ hasUI = true, branch = [] } = {}) {
  const session = { streaming: false, contextFails: false, branchFails: false, status: undefined, sent: [], branch };
  let context = branch.filter((entry) => entry.type === "custom_message");
  let queue = [];
  const handlers = new Map();
  const commands = new Map();
  const append = (entry) => {
    session.branch.push(entry);
    context.push(entry);
  };
  extension({
    registerFlag() {},
    getFlag: () => false,
    registerCommand: (name, command) => commands.set(name, command),
    on: (event, handler) => handlers.set(event, handler),
    appendEntry: (customType, data) => session.branch.push({ type: "custom", customType, data }),
    sendMessage: ({ customType }) => {
      session.sent.push(customType.replace("marshal-", ""));
      const entry = { type: "custom_message", customType };
      if (session.streaming) queue.push(entry);
      else append(entry);
    },
  });
  const ctx = {
    hasUI,
    ui: { setStatus: (_key, text) => (session.status = text), notify() {} },
    sessionManager: {
      getBranch: () => {
        if (session.branchFails) throw new Error("no branch");
        return [...session.branch];
      },
      buildSessionContext: () => {
        if (session.contextFails) throw new Error("no context");
        return { messages: context.map(({ customType }) => ({ role: "custom", customType })) };
      },
    },
  };
  const emit = (event, data = {}) => handlers.get(event)(data, ctx);
  return Object.assign(session, {
    emit,
    command: (args) => commands.get("marshal").handler(args, ctx),
    input: (text) => emit("input", { text }),
    flush() {
      queue.forEach(append);
      queue = [];
      session.streaming = false;
    },
    compact() {
      context = [];
      return emit("session_compact");
    },
  });
}

test("D2 off then on during a run leaves the rules as the final marker", async () => {
  const pi = piSession();
  await pi.emit("session_start");
  await pi.command("on");
  pi.streaming = true;
  await pi.command("off");
  await pi.command("on");
  assert.deepEqual(pi.sent, ["rules", "disabled", "rules"]);
  pi.flush();
  await pi.command("on");
  assert.deepEqual(pi.sent, ["rules", "disabled", "rules"]);
  assert.match(pi.status, /ADHD ON/);
});

test("D2 on twice during a run injects the rules once", async () => {
  const pi = piSession();
  pi.streaming = true;
  await pi.command("on");
  await pi.command("on");
  assert.deepEqual(pi.sent, ["rules"]);
});

test("D2 overlapping toggles end with a marker that matches the status", async () => {
  const pi = piSession();
  await pi.command("on");
  await Promise.all([pi.command(""), pi.command("")]);
  assert.match(pi.status, /ADHD ON/);
  assert.equal(pi.sent.at(-1), "rules");
});

test("D2 compaction re-injects flushed rules but not queued ones", async () => {
  const pi = piSession();
  await pi.command("on");
  await pi.compact();
  assert.deepEqual(pi.sent, ["rules", "rules"]);
  await pi.command("off");
  pi.streaming = true;
  await pi.command("on");
  await pi.compact();
  assert.deepEqual(pi.sent, ["rules", "rules", "disabled", "rules"]);
  pi.flush();
  await pi.compact();
  assert.equal(pi.sent.length, 5);
});

test("D2 a new session forgets the markers of the previous one", async () => {
  for (const event of ["session_start", "session_switch", "session_tree"]) {
    writeFileSync(join(agentDir, ".marshal-always"), "");
    const pi = piSession();
    await pi.emit("session_start");
    const before = pi.sent.length;
    pi.branch.length = 0;
    pi.contextFails = true;
    await pi.emit(event);
    rmSync(join(agentDir, ".marshal-always"));
    assert.equal(pi.sent.length, before + 1, event);
  }
});

test("D3 the shared matcher classifies every phrase", () => {
  for (const [text, kind] of PHRASES) assert.equal(classifyModeMessage(text), kind, text);
});

test("D3 the Pi extension follows the matcher", async () => {
  for (const [text, kind] of PHRASES) {
    if (kind === "start") continue;
    const pi = piSession();
    await pi.command("on");
    const result = await pi.input(text);
    assert.equal(pi.status === undefined, kind !== null, text);
    assert.equal(result.action, kind === "stop" ? "handled" : "continue", text);
  }
  const headless = piSession({ hasUI: false });
  assert.deepEqual(await headless.input("normal mode"), { action: "continue" });
  await headless.command("on");
  assert.deepEqual(await headless.input("normal mode"), {
    action: "transform",
    text: "Reply with exactly: ADHD mode disabled.",
  });
});

test("D4 an unreadable context still gets one disabled notice", async () => {
  for (const branchFails of [false, true]) {
    const pi = piSession();
    Object.assign(pi, { contextFails: true, branchFails });
    await pi.command("on");
    await pi.compact();
    assert.deepEqual(pi.sent, ["rules"]);
    await pi.input("normal mode");
    assert.equal(pi.status, undefined);
    assert.deepEqual(pi.sent, ["rules", "disabled"]);
    await pi.compact();
    await pi.command("off");
    assert.deepEqual(pi.sent, ["rules", "disabled"]);
  }
});

test("D4 saved state stands in for an unreadable context after a restart", async () => {
  const saved = (enabled) => ({ type: "custom", customType: "marshal-state", data: { enabled } });
  const on = piSession({ branch: [saved(true)] });
  on.contextFails = true;
  await on.emit("session_start");
  assert.deepEqual(on.sent, []);
  await on.command("off");
  assert.deepEqual(on.sent, ["disabled"]);

  const off = piSession({ branch: [saved(true), saved(false)] });
  off.contextFails = true;
  await off.emit("session_start");
  await off.compact();
  assert.deepEqual(off.sent, []);
});
