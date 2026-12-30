import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  getAgentDir,
  type ExtensionAPI,
  type ExtensionContext,
} from "@earendil-works/pi-coding-agent";
import { contextMessages, markersIn } from "./context-compat";
import { classifyModeMessage } from "../hooks/mode-phrases.mjs";

const EXTENSION_DIR = dirname(fileURLToPath(import.meta.url));
const SKILL_PATH = join(
  EXTENSION_DIR,
  "..",
  "skills",
  "marshal",
  "SKILL.md",
);
const STATE_ENTRY_TYPE = "marshal-state";
const RULES_MESSAGE_TYPE = "marshal-rules";
const DISABLED_MESSAGE_TYPE = "marshal-disabled";
const MARKER_TYPES = [RULES_MESSAGE_TYPE, DISABLED_MESSAGE_TYPE] as const;
const STATUS_KEY = "marshal";
const DISABLE_CONFIRMATION = "ADHD mode disabled.";
const RULES_HEADER =
  'ADHD MODE ACTIVE. The ruleset below applies to every response until turned off. "stop adhd mode" or "normal mode" turns it off for this session.';
const DISABLED_NOTICE =
  "ADHD MODE OFF. Ignore the marshal ruleset injected earlier in this conversation and return to your default response style.";

type Marker = (typeof MARKER_TYPES)[number];

type SessionRecord = {
  savedState: boolean | undefined;
  /** Rules and disabled notices in the session file, summarized ones included. */
  markerCount: number;
  /** The newest marker in the model's context; undefined when there is none. */
  contextMarker: Marker | undefined;
  /** False when the runtime could not build the context. */
  contextKnown: boolean;
};

type AdhdModeState = {
  enabled: boolean;
};

type AdhdConfig = {
  alwaysOn?: boolean;
  hideStatus?: boolean;
};

type OmpSessionSwitchAPI = {
  on(
    event: "session_switch",
    handler: (event: unknown, ctx: ExtensionContext) => Promise<void>,
  ): unknown;
};

function loadConfig(): AdhdConfig {
  try {
    return JSON.parse(
      readFileSync(join(getAgentDir(), "marshal.json"), "utf8"),
    );
  } catch {
    return {};
  }
}

// The block may be empty, so the body between the delimiters is optional.
function stripFrontmatter(content: string): string {
  return content
    .replace(
      /^---[^\S\r\n]*\r?\n(?:[\s\S]*?\r?\n)?---[^\S\r\n]*(?:\r?\n|$)/,
      "",
    )
    .trim();
}

function loadRules(): string {
  let content: string;

  try {
    // A UTF-8 byte order mark would hide the frontmatter from stripFrontmatter.
    content = readFileSync(SKILL_PATH, "utf8").replace(/^\uFEFF/, "");
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    throw new Error(
      `Unable to load marshal rules from ${SKILL_PATH}: ${reason}`,
    );
  }

  const rules = stripFrontmatter(content);
  if (!rules) {
    throw new Error(`The marshal rules file is empty: ${SKILL_PATH}`);
  }

  return rules;
}

async function branchEntries(
  ctx: ExtensionContext,
): Promise<ReturnType<ExtensionContext["sessionManager"]["getBranch"]>> {
  try {
    return await ctx.sessionManager.getBranch();
  } catch {
    // Switching the mode must still work when the branch cannot be read.
    return [];
  }
}

/**
 * Read what the session says about the mode.
 *
 * Only the newest context marker counts: a later "disabled" notice cancels an
 * earlier ruleset, and compaction drops summarized entries so the ruleset has to
 * be injected again. When the context cannot be read, the newest record on the
 * branch, a marker or a saved state, stands in for it.
 */
async function readSession(ctx: ExtensionContext): Promise<SessionRecord> {
  const messages = await contextMessages(ctx.sessionManager);
  let savedState: boolean | undefined;
  let branchMarker: Marker | undefined;
  let markerCount = 0;

  for (const entry of await branchEntries(ctx)) {
    const [marker] = markersIn([entry], MARKER_TYPES);
    if (marker) {
      branchMarker = marker;
      markerCount += 1;
      continue;
    }

    if (entry.type !== "custom" || entry.customType !== STATE_ENTRY_TYPE) {
      continue;
    }

    const data = entry.data as Partial<AdhdModeState> | undefined;
    if (typeof data?.enabled === "boolean") {
      savedState = data.enabled;
      branchMarker = savedState ? RULES_MESSAGE_TYPE : DISABLED_MESSAGE_TYPE;
    }
  }

  return {
    savedState,
    markerCount,
    contextMarker: messages
      ? markersIn(messages, MARKER_TYPES).at(-1)
      : branchMarker,
    contextKnown: messages !== undefined,
  };
}

export default function marshalExtension(pi: ExtensionAPI) {
  const rules = loadRules();
  const alwaysOnFlag = join(getAgentDir(), ".marshal-always");
  const config = loadConfig();
  let enabled = false;
  // Pi queues a message sent during a run until the turn ends, so the context
  // lags behind. The last marker sent since the context was last trusted is
  // therefore newer than any marker the context shows.
  let sentMarker: Marker | undefined;
  let sentCount = 0;
  let markerCountAtReset = 0;

  const updateStatus = (ctx: ExtensionContext): void => {
    if (!enabled || config.hideStatus) {
      ctx.ui.setStatus(STATUS_KEY, undefined);
      return;
    }

    // ctx.ui.theme is undefined outside interactive mode (RPC/print web-ui
    // path) — fall back to plain text so session_start never throws.
    const theme = ctx.ui.theme as unknown as { fg?: (c: string, t: string) => string } | undefined;
    const dot = theme?.fg?.("success", "●") ?? "●";
    const label = theme?.fg?.("accent", "ADHD ON") ?? "ADHD ON";
    ctx.ui.setStatus(STATUS_KEY, `${dot} ${label}`);
  };

  const forgetSentMarkers = (session: SessionRecord): void => {
    sentMarker = undefined;
    sentCount = 0;
    markerCountAtReset = session.markerCount;
  };

  const sendMarker = (customType: Marker, content: string): void => {
    pi.sendMessage(
      { customType, content, display: false },
      { triggerTurn: false },
    );
    sentMarker = customType;
    sentCount += 1;
  };

  /**
   * Keep the conversation in sync with the current mode, the way the Claude Code
   * SessionStart hook does: inject the ruleset once, never per request.
   *
   * This and its callers do not await between reading `sentMarker` and sending,
   * so two overlapping commands cannot both act on the same marker.
   */
  const syncContext = (session: SessionRecord, wasEnabled: boolean): void => {
    let marker = sentMarker ?? session.contextMarker;
    // Nothing is on record, but an enabled mode means the rules were injected.
    if (!marker && !session.contextKnown && wasEnabled) {
      marker = RULES_MESSAGE_TYPE;
    }

    if (enabled && marker !== RULES_MESSAGE_TYPE) {
      sendMarker(RULES_MESSAGE_TYPE, `${RULES_HEADER}\n\n${rules}`);
    } else if (!enabled && marker === RULES_MESSAGE_TYPE) {
      sendMarker(DISABLED_MESSAGE_TYPE, DISABLED_NOTICE);
    }
  };

  const restoreState = async (ctx: ExtensionContext): Promise<void> => {
    const session = await readSession(ctx);
    const enabledByDefault =
      pi.getFlag("adhd") === true ||
      config.alwaysOn === true ||
      existsSync(alwaysOnFlag);

    forgetSentMarkers(session);
    enabled = session.savedState ?? enabledByDefault;
    updateStatus(ctx);
    syncContext(session, false);
  };

  const resyncAfterCompaction = async (ctx: ExtensionContext): Promise<void> => {
    const session = await readSession(ctx);
    // Compaction can finish while a marker sent during it is still queued.
    // Sending again would then duplicate it. A branch without any marker is no
    // evidence of a queue: the runtime may not list custom messages there.
    const queued =
      session.markerCount > 0 &&
      session.markerCount - markerCountAtReset < sentCount;

    if (session.contextKnown && !queued) {
      forgetSentMarkers(session);
    }
    syncContext(session, enabled);
  };

  const setEnabled = async (
    next: boolean | "toggle",
    ctx: ExtensionContext,
  ): Promise<void> => {
    const session = await readSession(ctx);
    const wasEnabled = enabled;

    enabled = next === "toggle" ? !enabled : next;
    pi.appendEntry(STATE_ENTRY_TYPE, { enabled } satisfies AdhdModeState);
    updateStatus(ctx);
    syncContext(session, wasEnabled);
    ctx.ui.notify(`ADHD mode ${enabled ? "enabled" : "disabled"}`, "info");
  };

  pi.registerFlag("adhd", {
    description: "Start with ADHD-friendly output enabled",
    type: "boolean",
    default: false,
  });

  pi.registerCommand("marshal", {
    description: "Toggle ADHD-friendly output for this session",
    handler: async (args, ctx) => {
      const argument = args.trim().toLowerCase();

      if (argument === "") {
        await setEnabled("toggle", ctx);
        return;
      }

      if (argument === "on") {
        await setEnabled(true, ctx);
        return;
      }

      if (argument === "off" || argument === "stop") {
        await setEnabled(false, ctx);
        return;
      }

      ctx.ui.notify("Usage: /marshal [on|off]", "warning");
    },
  });

  pi.on("input", async (event, ctx) => {
    const input = event.text.trim().toLowerCase();

    // Keep the built-in skill command working as an alias without letting Pi
    // expand a second copy of the same rules into the conversation.
    if (input === "/skill:marshal") {
      await setEnabled(true, ctx);
      return { action: "handled" };
    }

    const request = enabled ? classifyModeMessage(event.text) : null;

    if (request === "stop") {
      await setEnabled(false, ctx);

      if (ctx.hasUI) {
        return { action: "handled" };
      }

      return {
        action: "transform",
        text: `Reply with exactly: ${DISABLE_CONFIRMATION}`,
      };
    }

    if (request === "stop-then-task") {
      await setEnabled(false, ctx);
    }

    return { action: "continue" };
  });

  pi.on("session_start", async (_event, ctx) => {
    await restoreState(ctx);
  });
  // OMP emits session_switch instead of session_start for /new, /resume and
  // /fork. Pi never emits it, and Pi's types do not declare it.
  (pi as unknown as OmpSessionSwitchAPI).on(
    "session_switch",
    async (_event, ctx) => {
      await restoreState(ctx);
    },
  );
  pi.on("session_tree", async (_event, ctx) => {
    await restoreState(ctx);
  });
  pi.on("session_compact", async (_event, ctx) => {
    await resyncAfterCompaction(ctx);
  });
}
