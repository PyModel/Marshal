// OpenCode V1 (1.18.29+) uses server(); V2 uses setup().
// Both register the canonical skill, slash command, and opt-in always-on hook.

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createSessionModes, typedTexts } from '../../hooks/mode-phrases.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const skillsDir = path.resolve(__dirname, '../../skills');
const skillPath = path.join(skillsDir, 'marshal', 'SKILL.md');
const commandPath = path.join(__dirname, '..', 'command', 'marshal.md');

const SKILL_ID = 'marshal';
const ACTIVATION = 'Apply these marshal rules for the rest of this session.';
const FALLBACK_DESCRIPTION =
  'Shape output for a reader with ADHD: lead with the next action, number ' +
  'multi-step work, restate state across turns, suppress tangents, give ' +
  'specific time estimates, make wins visible.';

// Command frontmatter is JSON so both loaders can share metadata without a YAML parser.
async function commandDefinition() {
  const raw = await fs.promises.readFile(commandPath, 'utf8');
  const match = raw.match(/^---[^\S\r\n]*\r?\n([\s\S]*?)\r?\n---[^\S\r\n]*(?:\r?\n|$)([\s\S]*)$/);
  if (!match) throw new Error('Missing command frontmatter');
  return { ...JSON.parse(match[1]), template: match[2].trim() };
}

const flagPath = path.join(
  process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config'),
  'opencode',
  '.marshal-always',
);

// Match the shared hooks' frontmatter stripping and newline handling. The
// block may be empty, so the body between the delimiters is optional.
function rulesetBody() {
  return fs
    .readFileSync(skillPath, 'utf8')
    .replace(/^\uFEFF/, '') // a UTF-8 byte order mark would hide the frontmatter
    .replace(/^---[^\S\r\n]*\r?\n(?:[\s\S]*?\r?\n)?---[^\S\r\n]*(?:\r?\n|$)/, '')
    .replace(/(?:\r?\n)+$/, '');
}

function alwaysOnInjection() {
  try {
    if (!fs.existsSync(flagPath)) return null;
    const header =
      'ADHD MODE ACTIVE (always-on). The ruleset below applies to every ' +
      'response. "stop adhd mode" or "normal mode" turns it off for this ' +
      'session; delete ' + flagPath + ' to turn always-on off for good.';
    return header + '\n\n' + rulesetBody();
  } catch {
    return null;
  }
}

export default {
  id: SKILL_ID,

  async setup(ctx) {
    const modes = createSessionModes();

    try {
      const content = rulesetBody();
      await ctx.skill.transform((editor) => {
        if (editor.get(SKILL_ID)) return;
        editor.add({
          id: SKILL_ID,
          name: SKILL_ID,
          description: FALLBACK_DESCRIPTION,
          path: skillPath,
          content,
        });
      });
    } catch {
      // Keep the command available if skill registration fails.
    }

    try {
      const command = await commandDefinition();
      const bundledRules = rulesetBody();
      const template = ACTIVATION + '\n\n' + bundledRules;
      if (typeof ctx.permission?.assert !== 'function') {
        throw new Error('Cannot check OpenCode skill permission');
      }
      const existing = await ctx.command.list();
      if (!Array.isArray(existing?.data) || !existing.data.every((item) => typeof item?.name === 'string')) {
        throw new Error('Cannot inspect existing OpenCode commands');
      }
      if (!existing.data.some((item) => item.name === SKILL_ID)) {
        await ctx.command.transform((editor) => {
          editor.add({
            name: SKILL_ID,
            description: command.description || FALLBACK_DESCRIPTION,
            execute: async ({ sessionID, prompt, delivery }) => {
              await ctx.permission.assert({
                sessionID,
                action: 'skill',
                resources: [SKILL_ID],
                save: [SKILL_ID],
              });
              modes.observe(sessionID, `/${SKILL_ID}`);
              return ctx.session.prompt({
                ...prompt,
                sessionID,
                text: prompt.text ? `${template}\n\n${prompt.text}` : template,
                delivery,
              });
            },
          });
        });
      }
    } catch {
      // Keep skill discovery available if command registration fails.
    }

    let promptHook = false;
    try {
      await ctx.session.hook('prompt', (event) => {
        modes.observe(event.sessionID, event.prompt?.text);
      });
      promptHook = true;
    } catch {
      // The context hook falls back to the message history.
    }

    try {
      await ctx.session.hook('context', (event) => {
        // The prompt hook sees each message live. History covers a session that
        // was opened before this process started, and a host without that hook.
        if (!promptHook || modes.get(event.sessionID) === undefined) {
          for (const message of event.messages ?? []) {
            if (message?.role !== 'user') continue;
            for (const text of typedTexts(message.content)) {
              modes.observe(event.sessionID, text.startsWith(ACTIVATION) ? `/${SKILL_ID}` : text);
            }
          }
        }
        if (modes.get(event.sessionID) === false) return;

        const injected = alwaysOnInjection();
        if (!injected) return;
        event.system.push({ type: 'text', text: injected });
      });
    } catch {
      // Optional hook failures must not block plugin loading.
    }
  },

  async server() {
    const modes = createSessionModes();

    return {
      config: async (config) => {
        config.skills = config.skills || {};
        config.skills.paths = config.skills.paths || [];
        if (!config.skills.paths.includes(skillsDir)) config.skills.paths.push(skillsDir);

        // Preserve a native or user-defined command with the same name.
        try {
          config.command = config.command || {};
          if (!config.command[SKILL_ID]) {
            config.command[SKILL_ID] = await commandDefinition();
          }
        } catch {
          // Keep skill discovery available if command registration fails.
        }
      },

      'chat.message': async (input, output) => {
        for (const text of typedTexts(output?.parts)) modes.observe(input?.sessionID, text);
      },

      // OpenCode expands /marshal to its template before chat.message.
      'command.execute.before': async (input) => {
        modes.observe(input?.sessionID, `/${input?.command} ${input?.arguments ?? ''}`);
      },

      // A request without a sessionID cannot be matched to a stop phrase, so it
      // keeps the ruleset.
      'experimental.chat.system.transform': async (input, output) => {
        if (modes.get(input?.sessionID) === false) return;
        const injected = alwaysOnInjection();
        if (!injected) return;

        if (output.system.length > 0) {
          output.system[output.system.length - 1] += '\n\n' + injected;
        } else {
          output.system.push(injected);
        }
      },
    };
  },
};
