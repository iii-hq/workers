/**
 * The `iii` plugin for one headless `claude::run` turn, on this worker's own
 * host, and the environment of the turn's Claude process read now:
 * `III_MCP_URL` (the http worker's address plus `/mcp`) and `III_CLI`.
 *
 * The published plugin is installed for a folder of the worker's own and
 * loaded by its path, so nothing is installed in, looked up from or read out
 * of the folder the turn runs in.
 */

import { accessSync, constants } from 'node:fs';
import { homedir } from 'node:os';
import { delimiter, join } from 'node:path';
import type { IIIClient } from 'iii-sdk';
import type { Config } from '../config.js';
import {
  ensurePlugin,
  mcpEnv,
  pluginPath,
  readDefaultProfile,
  resolveWorkerMcp,
} from './install.js';
import { localRun } from './local-run.js';

export type HeadlessPlugin = {
  /** The plugin's folder, to load it by; '' when the turn runs without it. */
  path: string;
  mcp: { url: string; detail: string; available: boolean };
  /** The default profile as text to append; '' without mcp-server or the profile. */
  mode: string;
  /** The whole environment of the turn's Claude process. */
  env: Record<string, string>;
  detail: string;
};

/** `III_CLI` when the worker has one, else `iii` found on PATH, else ''. */
export function iiiCli(env: NodeJS.ProcessEnv = process.env): string {
  if (env.III_CLI?.trim()) return env.III_CLI.trim();
  for (const dir of (env.PATH ?? '').split(delimiter)) {
    if (!dir) continue;
    const candidate = join(dir, 'iii');
    try {
      accessSync(candidate, constants.X_OK);
      return candidate;
    } catch {
      // not here
    }
  }
  return '';
}

function processEnv(): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (typeof v === 'string') env[k] = v;
  return env;
}

/** The worker's own folder for the plugin install, beside Claude Code's files. */
export function pluginFolder(env: NodeJS.ProcessEnv = process.env): string {
  return join(env.CLAUDE_CONFIG_DIR?.trim() || join(homedir(), '.claude'), 'iii-claude-code');
}

type PluginCheck = { path: string; detail: string };

/** Never throws: every turn that waits for it then runs without the plugin. */
async function checkPlugin(claude: string): Promise<PluginCheck> {
  try {
    const own = pluginFolder();
    const made = await localRun('mkdir', ['-p', own], '/');
    // Claude Code records the folder resolved.
    const real = await localRun('pwd', ['-P'], own);
    const folder = real.exit_code === 0 ? real.stdout.trim() : '';
    if (!folder) {
      const why = (made.stderr || real.stderr).trim();
      return { path: '', detail: `the iii plugin is not loaded: ${own} is not reachable (${why})` };
    }
    const status = await ensurePlugin(localRun, claude, folder);
    if (status.state === 'failed') return { path: '', detail: status.detail };
    const path = await pluginPath(localRun, claude, folder);
    if (path) return { path, detail: status.detail };
    return {
      path: '',
      detail: 'the iii plugin is not loaded: `claude plugin list --json` names no path for it',
    };
  } catch (err) {
    return { path: '', detail: `the iii plugin is not loaded: ${String(err)}` };
  }
}

/** The check that is running: turns that start meanwhile share its result. */
let checking: Promise<PluginCheck> | undefined;

export async function headlessPlugin(
  iii: IIIClient,
  cfg: Config,
  withPlugin: boolean,
): Promise<HeadlessPlugin> {
  const mcp = await resolveWorkerMcp(iii);
  const env = { ...processEnv(), ...mcpEnv(mcp.url, iiiCli()) };
  if (!withPlugin) return { path: '', mcp, mode: '', env, detail: '' };

  checking ??= checkPlugin(cfg.claude_executable || 'claude').finally(() => {
    checking = undefined;
  });
  const { path, detail } = await checking;
  const details = [mcp.detail, detail];
  let mode = '';
  if (mcp.available) {
    const profile = await readDefaultProfile(iii);
    mode = profile.text;
    if (!mode) details.push(`the default profile is not appended: ${profile.detail}`);
  }
  return { path, mcp, mode, env, detail: details.filter(Boolean).join('; ') };
}
