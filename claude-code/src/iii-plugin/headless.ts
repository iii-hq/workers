/**
 * The `iii` plugin for one headless `claude::run` turn, on this worker's own
 * host: the published plugin checked (and installed, scope local) in the
 * folder the turn runs in, and the environment of the turn's Claude process
 * read now: `III_MCP_URL` (the http worker's address plus `/mcp`) and
 * `III_CLI`. No plugin copy, no `--plugin-dir`: the turn loads the plugin
 * from the folder's local settings (`settingSources: ['local']`).
 *
 * With `host_bridge` on, the turn's Claude process runs on the terminal host
 * instead, so all of it happens there: the folder is resolved and the plugin
 * checked through `ide` with the host's `claude`, and the environment is the
 * prepared host's, never this worker's own.
 */

import { accessSync, constants } from 'node:fs';
import { delimiter, join } from 'node:path';
import type { IIIClient } from 'iii-sdk';
import type { Config } from '../config.js';
import {
  ensurePlugin,
  mcpEnv,
  type PluginStatus,
  readDefaultMcp,
  resolveWorkerMcp,
} from './install.js';
import { localRun } from './local-run.js';
import { type HostPrepared, hostRunner } from '../terminal/workspace.js';

export type HeadlessPlugin = {
  /** The plugin check; null when the iii context is off (nothing touched). */
  status: PluginStatus | null;
  mcp: { url: string; detail: string; available: boolean };
  /** default-mcp as text to append; '' without mcp-server or the profile. */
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

/**
 * A bridged turn's environment: the prepared host's (its user, so the host's
 * keychain login is found) and the MCP address, with the host's `iii` CLI.
 * No `III_URL`: the host child inherits `ide`'s own address of the engine.
 */
function bridgedEnv(host: HostPrepared, mcpUrl: string): Record<string, string> {
  const { III_URL: _workerUrl, ...env } = host.env;
  return { ...env, ...mcpEnv(mcpUrl, host.bridge) };
}

function processEnv(): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (typeof v === 'string') env[k] = v;
  return env;
}

export async function headlessPlugin(
  iii: IIIClient,
  cfg: Config,
  cwd: string,
  withPlugin: boolean,
  /** The cached prepared terminal host; read only with `host_bridge` on. */
  host?: HostPrepared,
): Promise<HeadlessPlugin> {
  const mcp = await resolveWorkerMcp(iii);
  const bridged = cfg.host_bridge ? host : undefined;
  const env = bridged
    ? bridgedEnv(bridged, mcp.url)
    : { ...processEnv(), ...mcpEnv(mcp.url, iiiCli()) };
  const hostDetail = bridged ? bridged.detail : '';
  if (!withPlugin) return { status: null, mcp, mode: '', env, detail: hostDetail };

  const run = bridged ? hostRunner(iii) : localRun;
  // Bridged, an empty folder is `ide`'s default directory: `cwd` is left out.
  const asked = bridged ? cwd : cwd || process.cwd();
  const real = await run('pwd', ['-P'], asked).catch((err) => ({
    stdout: '',
    stderr: String(err),
    exit_code: 1,
  }));
  const folder = real.exit_code === 0 ? real.stdout.trim() : '';
  const where = asked || "ide's default directory";
  const claude = bridged ? bridged.executable : cfg.claude_executable || 'claude';
  const status: PluginStatus = folder
    ? await ensurePlugin(run, claude, folder)
    : {
        state: 'failed',
        folder: asked,
        detail: `the iii plugin is not loaded: ${where} is not reachable (${real.stderr.trim()})`,
      };
  const details = [hostDetail, mcp.detail, status.detail];
  let mode = '';
  if (mcp.available) {
    const profile = await readDefaultMcp(iii);
    mode = profile.text;
    if (!mode) details.push(`default-mcp is not appended: ${profile.detail}`);
  }
  return { status, mcp, mode, env, detail: details.filter(Boolean).join('; ') };
}
