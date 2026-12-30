// The one definition of the phrases that switch ADHD mode on and off. The
// SessionStart hook, the OpenCode and MiMo plugins, and the Pi extension import
// it. always-on.sh and always-on.ps1 cannot, so they carry a port;
// tests/legacy-hosts.test.mjs runs the same phrases through all of them.

const PHRASE = "(?:stop adhd mode|normal mode|turn off adhd mode|adhd mode off)";
const PREFIX = "(?:(?:please|ok|okay)[,.!]? )*";
const SUFFIX = "(?:[,.!]? (?:please|now|thanks))*";
const STOP_ONLY = new RegExp(`^${PREFIX}${PHRASE}${SUFFIX}$`);
// A question mark is deliberately not a separator: "normal mode?" is a question.
const STOP_THEN_TASK = new RegExp(
  `^${PREFIX}${PHRASE}${SUFFIX}(?:[.,;:!]|\\n| (?:and|then)\\b| [-\\u2013\\u2014] )(?=[^]*[\\p{L}\\p{N}])`,
  "u",
);
const START_ONLY = new RegExp(
  `^${PREFIX}(?:adhd mode on|turn on adhd mode|start adhd mode)${SUFFIX}$`,
);
// Claude Code records a slash command as <command-name>/marshal:marshal</...>.
const RECORDED_COMMAND = /<command-name>\/(?:marshal:)?marshal<\/command-name>/;
const RECORDED_OFF = /<command-args>\s*(?:off|stop)\s*<\/command-args>/;
const TYPED_COMMAND = /^(?:\/(?:marshal:|skill:)?|\$)marshal(?![\w:/.-])\s*([^]*)$/;

function normalize(text) {
  return String(text)
    .toLowerCase()
    .replace(/[\u2018\u2019\u201A\u201B]/g, "'")
    .replace(/[\u201C\u201D\u201E\u201F]/g, '"')
    .replace(/\s*[\r\n]\s*/g, "\n")
    .replace(/[^\S\n]+/g, " ")
    .trim();
}

/** Classify a user message: "stop", "stop-then-task", "start", or null. */
export function classifyModeMessage(text) {
  const message = normalize(text);

  if (message.startsWith("<command-") && RECORDED_COMMAND.test(message)) {
    return RECORDED_OFF.test(message) ? "stop" : "start";
  }
  const command = message.match(TYPED_COMMAND);
  if (command) return /^(?:off|stop)$/.test(command[1]) ? "stop" : "start";

  const bare = message
    .replace(/\n/g, " ")
    .replace(/^["'` ]+/, "")
    .replace(/["'`.!,;: ]+$/, "");
  if (STOP_ONLY.test(bare)) return "stop";
  if (START_ONLY.test(bare)) return "start";
  return STOP_THEN_TASK.test(message) ? "stop-then-task" : null;
}

/** Apply a user message to a known on/off state; other text leaves it alone. */
export function nextMode(current, text) {
  const kind = classifyModeMessage(text);
  return kind === null ? current : kind === "start";
}

/**
 * Per-session on/off switches held in the plugin process. `get` returns
 * undefined until the user has switched the mode in that session. The oldest
 * switches are forgotten so a long-lived server cannot grow without bound.
 */
export function createSessionModes(limit = 1000) {
  const modes = new Map();
  return {
    get: (sessionID) => modes.get(sessionID),
    observe(sessionID, text) {
      if (!sessionID || typeof text !== "string") return;
      const mode = nextMode(undefined, text);
      if (mode === undefined) return;
      modes.delete(sessionID);
      modes.set(sessionID, mode);
      if (modes.size > limit) modes.delete(modes.keys().next().value);
    },
  };
}

/** The text the user typed, from OpenCode message content or parts. */
export function typedTexts(content) {
  if (typeof content === "string") return [content];
  if (!Array.isArray(content)) return [];
  return content
    .filter(
      (part) =>
        part?.type === "text" && !part.synthetic && typeof part.text === "string",
    )
    .map((part) => part.text);
}
