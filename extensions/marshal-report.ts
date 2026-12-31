// Pi and OMP load this extension. It adds the reply rules to the system prompt of every run.
import { readFileSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { autoUpdate } from "../hooks/auto-update.mjs";

const HEADING = "## User-facing reports";
const root = realpathSync(join(dirname(fileURLToPath(import.meta.url)), ".."));

// Pi passes one string. OMP passes a list of blocks and expects a list back.
type Prompt = string | string[];
type Host = {
  on(event: "session_start", handler: () => void): unknown;
  on(
    event: "before_agent_start",
    handler: (event: { systemPrompt: Prompt }) => { systemPrompt: Prompt } | undefined,
  ): unknown;
};

/** The name and the update command of the host that installed this copy. Another copy, such as a checkout, has none. */
function updateCommand(): [string, string] | undefined {
  if (root.endsWith(join(sep, "git", "github.com", "PyModel", "Marshal"))) {
    return ["pi", "pi update --extension git:github.com/PyModel/Marshal"];
  }
  if (root.includes(join(sep, "plugins", "cache", "plugins", "marshal___marshal___"))) {
    // An upgrade alone installs what the local catalog last saw.
    return ["omp", "omp plugin marketplace update marshal && omp plugin upgrade marshal@marshal"];
  }
  return undefined;
}

export default function marshalReport(host: Host): void {
  const rules = readFileSync(join(root, "rules", "AGENTS.md"), "utf8").trimEnd();

  host.on("before_agent_start", ({ systemPrompt }) => {
    // marshal setup puts the same rules in the AGENTS.md of the host.
    if ([systemPrompt].flat().some((block) => block.includes(HEADING))) return undefined;
    return {
      systemPrompt: Array.isArray(systemPrompt)
        ? [...systemPrompt, rules]
        : [systemPrompt, rules].join("\n\n"),
    };
  });

  host.on("session_start", () => {
    if (process.env.PI_OFFLINE) return;
    const [name, command] = updateCommand() ?? [];
    if (name && command) autoUpdate(join(homedir(), "." + name, ".marshal-update"), command);
  });
}
