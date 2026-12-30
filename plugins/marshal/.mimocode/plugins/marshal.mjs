import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createSessionModes, typedTexts } from '../../hooks/mode-phrases.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const skillsDir = path.resolve(here, '../../skills');
const skillPath = path.join(skillsDir, 'marshal', 'SKILL.md');

function ruleset() {
  try {
    return fs.readFileSync(skillPath, 'utf8')
      .replace(/^---[^\S\r\n]*\r?\n[\s\S]*?\r?\n---[^\S\r\n]*(?:\r?\n|$)/, '')
      .replace(/(?:\r?\n)+$/, '');
  } catch {
    return null;
  }
}

function flagPath() {
  const config = process.env.MIMOCODE_HOME
    ? path.join(process.env.MIMOCODE_HOME, 'config')
    : path.join(process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config'), 'mimocode');
  return path.join(config, '.marshal-always');
}

export default {
  id: 'marshal',
  async server() {
    const modes = createSessionModes();
    return {
      config: async (config) => {
        config.skills ||= {};
        config.skills.paths ||= [];
        if (!config.skills.paths.includes(skillsDir)) config.skills.paths.push(skillsDir);
      },

      // MiMo reuses OpenCode's V1 hook API. On a host that does not call the next
      // two hooks, no stop phrase is seen and the ruleset stays on.
      'chat.message': async (input, output) => {
        for (const text of typedTexts(output?.parts)) modes.observe(input?.sessionID, text);
      },

      'command.execute.before': async (input) => {
        modes.observe(input?.sessionID, `/${input?.command} ${input?.arguments ?? ''}`);
      },

      // A request without a sessionID cannot be matched to a stop phrase, so it
      // keeps the ruleset.
      'experimental.chat.system.transform': async (input, output) => {
        if (modes.get(input?.sessionID) === false) return;
        if (!fs.existsSync(flagPath())) return;
        const content = ruleset();
        if (content === null) return;
        const message = 'ADHD MODE ACTIVE (always-on). The ruleset below applies to every response. '
          + '"stop adhd mode" or "normal mode" requests normal output; delete '
          + 'the MiMo always-on flag to turn it off for good.\n\n' + content;
        if (output.system.length) output.system[output.system.length - 1] += '\n\n' + message;
        else output.system.push(message);
      },
    };
  },
};
