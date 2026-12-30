// SessionStart hook: injects the full marshal ruleset when the user has
// opted in by creating a .marshal-always flag. Claude Code and Codex
// look in $CLAUDE_CONFIG_DIR (default ~/.claude); Copilot sessions (VS Code,
// Copilot CLI) pass MARSHAL_CLIENT=copilot and look in $COPILOT_HOME
// (default ~/.copilot). When CLAUDE_CODE_SUBPROCESS_ENV_SCRUB=1 strips
// CLAUDE_CONFIG_DIR in Claude Code, fall back to the parent directory of
// /plugins/cache/ before ~/.claude. Codex looks in $CODEX_HOME (default
// ~/.codex) first and then in the Claude locations. Never blocks session start:
// any failure exits 0.
//
// After a compaction or a resume the hook reads the transcript and stays silent
// when the user's latest mode switch turned ADHD mode off.
//
// Runs under Node so it works on macOS, Linux, and Windows. The shared
// launcher of each harness starts this module from the plugin-root
// environment rather than relying on platform-specific shell expansion for
// the script path. Native sh and PowerShell implementations remain available
// as fallbacks.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { nextMode } from "./mode-phrases.mjs";

const STDIN_LIMIT = 1024 * 1024;
const STDIN_TIMEOUT_MS = 2000;
// Tool output makes transcripts large, so a stop phrase can be far from the end.
// A stop phrase older than this window is not seen.
const TRANSCRIPT_LIMIT = 16 * 1024 * 1024;

// The host may leave stdin open, so stop at the first complete JSON value, at
// the size limit, or at the timeout.
async function readPayload() {
  if (process.stdin.isTTY) return {};
  const payload = await new Promise((resolve) => {
    const chunks = [];
    let size = 0;
    const parse = () => {
      try {
        return JSON.parse(
          Buffer.concat(chunks).toString("utf8").replace(/^\uFEFF/, ""),
        );
      } catch {
        return undefined;
      }
    };
    const finish = (value) => {
      clearTimeout(timer);
      process.stdin.destroy();
      resolve(value);
    };
    const timer = setTimeout(() => finish(undefined), STDIN_TIMEOUT_MS);
    process.stdin.on("data", (chunk) => {
      chunks.push(chunk);
      size += chunk.length;
      const value = parse();
      if (value !== undefined || size >= STDIN_LIMIT) finish(value);
    });
    process.stdin.on("end", () => finish(parse()));
    process.stdin.on("error", () => finish(undefined));
  });
  return payload !== null && typeof payload === "object" ? payload : {};
}

function readTail(file, limit) {
  const fd = fs.openSync(file, "r");
  try {
    const stat = fs.fstatSync(fd);
    if (!stat.isFile()) return "";
    const start = Math.max(0, stat.size - limit);
    const buffer = Buffer.alloc(stat.size - start);
    let length = 0;
    while (length < buffer.length) {
      const read = fs.readSync(
        fd,
        buffer,
        length,
        buffer.length - length,
        start + length,
      );
      if (read === 0) break;
      length += read;
    }
    const text = buffer.toString("utf8", 0, length);
    return start === 0 ? text : text.slice(text.indexOf("\n") + 1);
  } finally {
    fs.closeSync(fd);
  }
}

// Text the user typed in one transcript record. Claude Code writes
// {type:"user",message:{content}} and queued_command attachments; Codex writes
// {payload:{role:"user",content}} and {payload:{type:"user_message",message}}.
function userTexts(record) {
  if (record?.isMeta || record?.isCompactSummary || record?.isSidechain) {
    return [];
  }
  const source =
    record?.attachment ?? record?.payload ?? record?.message ?? record;
  const isUser =
    record?.type === "user" ||
    source?.role === "user" ||
    source?.type === "user_message" ||
    source?.type === "queued_command";
  if (!isUser) return [];
  const content =
    source.content ?? source.prompt ?? source.message ?? source.text;
  if (typeof content === "string") return [content];
  if (!Array.isArray(content)) return [];
  return content
    .filter((part) => part?.type === "text" || part?.type === "input_text")
    .map((part) => part.text);
}

function stoppedInTranscript({ source, transcript_path: transcript }) {
  if (source !== "compact" && source !== "resume") return false;
  if (typeof transcript !== "string") return false;
  let lines;
  try {
    lines = readTail(transcript, TRANSCRIPT_LIMIT).split("\n");
  } catch {
    // An unreadable transcript says nothing about the mode.
    return false;
  }
  let on = true;
  for (const line of lines) {
    if (!/adhd|normal|marshal/i.test(line)) continue;
    try {
      for (const text of userTexts(JSON.parse(line))) on = nextMode(on, text);
    } catch {
      // Skip a malformed record.
    }
  }
  return !on;
}

// $CODEX_HOME when it is set, or ~/.codex for a plugin installed under .codex.
function codexFlagPath(scriptDir) {
  if (process.env.CODEX_HOME) {
    return path.join(process.env.CODEX_HOME, ".marshal-always");
  }
  return scriptDir.split(path.sep).includes(".codex")
    ? path.join(os.homedir(), ".codex", ".marshal-always")
    : null;
}

function resolveFlagPath(scriptDir) {
  if (process.env.MARSHAL_CLIENT === "copilot") {
    const copilotDir =
      process.env.COPILOT_HOME || path.join(os.homedir(), ".copilot");
    return path.join(copilotDir, ".marshal-always");
  }

  if (process.env.QODER_PLUGIN_ROOT) {
    const dir = process.env.QODER_CONFIG_DIR || path.join(os.homedir(), ".qoder");
    return path.join(dir, ".marshal-always");
  }

  const codexFlag = codexFlagPath(scriptDir);
  if (codexFlag && fs.existsSync(codexFlag)) return codexFlag;

  if (process.env.CLAUDE_CONFIG_DIR) {
    return path.join(process.env.CLAUDE_CONFIG_DIR, ".marshal-always");
  }

  const isCodexOnly =
    Boolean(process.env.PLUGIN_ROOT) && !process.env.CLAUDE_PLUGIN_ROOT;
  if (!isCodexOnly) {
    const marker = `${path.sep}plugins${path.sep}cache${path.sep}`;
    const index = scriptDir.indexOf(marker);
    if (index > 0) {
      const cacheFlag = path.join(
        scriptDir.slice(0, index),
        ".marshal-always",
      );
      if (fs.existsSync(cacheFlag)) return cacheFlag;
    }
  }

  return path.join(os.homedir(), ".claude", ".marshal-always");
}

try {
  // Resolve SKILL.md relative to this script's own location, not a trusted env var.
  const scriptDir = path.dirname(fileURLToPath(import.meta.url));
  const flagPath = resolveFlagPath(scriptDir);

  // Only fire when the user has opted in.
  if (!fs.existsSync(flagPath)) process.exit(0);

  const skillPath = path.join(scriptDir, "..", "skills", "marshal", "SKILL.md");
  if (!fs.existsSync(skillPath)) process.exit(0);

  if (stoppedInTranscript(await readPayload())) process.exit(0);

  // Strip a leading YAML frontmatter block (--- ... --- at the very top of file).
  // The block may be empty, so the body between the delimiters is optional.
  const body = fs
    .readFileSync(skillPath, "utf8")
    .replace(/^\uFEFF/, "") // a UTF-8 byte order mark would hide the frontmatter
    .replace(
      /^---[^\S\r\n]*\r?\n(?:[\s\S]*?\r?\n)?---[^\S\r\n]*(?:\r?\n|$)/,
      "",
    )
    .replace(/(?:\r?\n)+$/, "");

  const text =
    "ADHD MODE ACTIVE (always-on). The ruleset below applies to every response. " +
    '"stop adhd mode" turns it off for this session; ' +
    `delete ${flagPath} to turn always-on off for good.\n\n${body}\n`;

  // Copilot only consumes a JSON object with additionalContext from a
  // sessionStart hook and ignores plain stdout; Claude Code and Codex take the
  // plain text as context.
  process.stdout.write(
    process.env.MARSHAL_CLIENT === "copilot"
      ? `${JSON.stringify({ additionalContext: text })}\n`
      : text,
  );
} catch {
  // Never block session start.
  process.exit(0);
}
