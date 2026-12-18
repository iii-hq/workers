/**
 * Everything a terminal session needs, in two steps, all of it on the
 * terminal host through the `shell::*` functions of the `ide` worker (this
 * worker never touches a local path for a terminal):
 *
 *   - `prepareHost`, at worker start and on a config change: the CLI
 *     installed, and the user a keychain login is looked up by. Slow on a
 *     cold host, and the same for every session.
 *   - `prepareSession`, right before EVERY terminal start (what
 *     `claude::terminal::describe` runs): the folder the session runs in.
 */

import type { IIIClient } from 'iii-sdk';
import type { TerminalConfig } from '../config.js';
import { exec, probe } from './host.js';

const INSTALL_CMD = 'curl -fsSL https://claude.ai/install.sh | bash';

export type HostPrepared = {
  executable: string;
  /** What every session runs with, beyond what the host already exports. */
  env: Record<string, string>;
  /** Empty when the host is ready; otherwise why it is not. */
  detail: string;
};

/**
 * What the session inventory (`../agents.ts`) reads of the terminal host: the
 * CLI it lists and stops sessions with, and the argv and folder it opens one
 * from. Sessions are prepared one by one (`prepareSession`), so the argv is
 * empty (the opened session's own prepared argv goes in front of a resume)
 * and so is the folder (a session without one opens in the compose project).
 */
export type Prepared = {
  workspace: string;
  executable: string;
  args: string[];
  env: Record<string, string>;
  detail: string;
};

export function inventoryHost(host: HostPrepared): Prepared {
  return {
    workspace: '',
    executable: host.executable,
    args: [],
    env: host.env,
    detail: host.detail,
  };
}

export type SessionSpec = {
  program: string;
  args: string[];
  /** The folder the session runs in, resolved (`pwd -P`). */
  cwd: string;
  env: Record<string, string>;
  /** Anything wrong that does not stop the session from opening. */
  detail: string;
  /** The compose project's folder: where a session runs when none is asked for. */
  project_dir: string;
};

export async function prepareHost(iii: IIIClient, config: TerminalConfig): Promise<HostPrepared> {
  const env = await sessionEnv(iii);
  const executable = await resolveExecutable(iii, config);
  let detail = '';
  if (!executable) {
    detail = config.auto_install
      ? 'claude could not be installed on the terminal host'
      : 'claude is not on the terminal host and auto_install is off';
  }
  return { executable, env, detail };
}

/**
 * The folder holding the compose file of the project this worker runs in
 * (the project with a `claude-code` container, else the only/first one), or
 * '' when there is no compose daemon to ask.
 */
export async function composeProjectDir(iii: IIIClient): Promise<string> {
  try {
    const res = await iii.call<
      unknown,
      { projects?: { file?: string; containers?: { container?: string }[] }[] }
    >({ function_id: 'compose::list', payload: {}, timeoutMs: 15_000 });
    const projects = (res?.projects ?? []).filter((p) => typeof p.file === 'string' && p.file);
    const mine =
      projects.find((p) => (p.containers ?? []).some((c) => c.container === 'claude-code')) ??
      projects[0];
    if (!mine?.file) return '';
    const cut = mine.file.lastIndexOf('/');
    return cut > 0 ? mine.file.slice(0, cut) : '/';
  } catch (err) {
    console.warn(`claude-code terminal: compose::list did not answer: ${String(err)}`);
    return '';
  }
}

export async function prepareSession(
  iii: IIIClient,
  config: TerminalConfig,
  host: HostPrepared,
  request: { cwd?: string },
): Promise<SessionSpec> {
  if (!host.executable) {
    throw new Error(host.detail || 'claude is not available on the terminal host');
  }
  const project = await composeProjectDir(iii);
  const asked = request.cwd?.trim() || project;
  if (!asked) {
    throw new Error(
      'no folder to run Claude in: pass `cwd`, or run the worker in a compose project (compose::list names none)',
    );
  }
  // The folder must exist on the terminal host, and Claude Code records its
  // sessions by the resolved path, so the session runs in that one.
  const real = await exec(iii, 'pwd', { args: ['-P'], cwd: asked, timeoutMs: 5 * 60_000 }).catch(
    (err) => ({
      stdout: '',
      stderr: String(err),
      exit_code: 1,
    }),
  );
  const folder = real.exit_code === 0 ? real.stdout.trim() : '';
  if (!folder) {
    throw new Error(
      `the folder ${asked} is not reachable on the terminal host: ${real.stderr.trim()}`,
    );
  }

  return {
    program: host.executable,
    args: [...config.args],
    cwd: folder,
    env: host.env,
    detail: '',
    project_dir: project,
  };
}

/**
 * What a session runs with, beyond what the terminal host already exports.
 *
 * `III_URL` is the engine this worker talks to: the `iii` CLI, and any
 * worker Claude writes, connect there.
 *
 * `USER` is the reason it can log in at all. Claude Code keeps its
 * subscription credentials in the OS keychain and looks them up by the current
 * user, and a worker's environment is NOT the operator's shell: compose clears
 * it and re-seeds an allowlist, so a daemon started without `USER` hands every
 * child a blank one. Asking the terminal host who it is costs one call.
 *
 * `COLORFGBG` says light-on-dark: the page paints a dark terminal.
 */
async function sessionEnv(iii: IIIClient): Promise<Record<string, string>> {
  const env: Record<string, string> = {
    III_URL: process.env.III_URL ?? 'ws://127.0.0.1:49134',
    COLORFGBG: '15;0',
  };
  const user = await probe(iii, 'id -un');
  if (user) {
    env.USER = user;
    env.LOGNAME = user;
  } else {
    console.warn(
      'claude-code terminal: the terminal host did not name its user; a keychain login may read as signed out',
    );
  }
  return env;
}

async function resolveExecutable(iii: IIIClient, config: TerminalConfig): Promise<string> {
  if (config.executable) return config.executable;
  const found = await probe(iii, 'command -v claude');
  if (found) return found;
  if (!config.auto_install) return '';
  console.log(`claude not found on the terminal host — installing: ${INSTALL_CMD}`);
  try {
    await exec(iii, 'bash', { args: ['-c', INSTALL_CMD], timeoutMs: 10 * 60_000 });
  } catch (err) {
    console.warn(`claude install failed: ${String(err)}`);
    return '';
  }
  // The installer lands in ~/.local/bin, which a non-login shell may not have
  // on PATH yet.
  return (await probe(iii, 'command -v claude')) || (await probe(iii, 'ls ~/.local/bin/claude'));
}
