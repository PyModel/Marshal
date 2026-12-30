// Antigravity reads JSON from a SessionStart hook. A system message keeps the rules out of the
// user turn: a user message would follow the first prompt and compete with it as a request.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

let result = {};
try {
  const flag = path.join(os.homedir(), ".gemini", "antigravity-cli", ".marshal-always");
  if (fs.existsSync(flag)) {
    const skill = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "skills", "marshal-report", "SKILL.md");
    const body = fs.readFileSync(skill, "utf8")
      .replace(/^---[^\S\r\n]*\r?\n[\s\S]*?\r?\n---[^\S\r\n]*(?:\r?\n|$)/, "")
      .replace(/(?:\r?\n)+$/, "");
    result = { injectSteps: [{ systemMessage: { systemMessage: `Marshal reporting is enabled for this session. Use the following format for every user-facing reply.\n\n${body}\n` } }] };
  }
} catch {
  // A missing flag, skill, or inaccessible file must not block the session.
}
process.stdout.write(JSON.stringify(result));
