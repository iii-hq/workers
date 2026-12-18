/**
 * The engine's mcp-server, attached to Claude sessions by this worker itself.
 *
 * No Claude Code plugin is installed, fetched or built in: a headless
 * `claude::run` turn gets an `mcpServers` entry (`iii`, over HTTP), a terminal
 * session gets the same through `--mcp-config`, plus `--settings` for the
 * hooks that report its activity to `claude::terminal::activity`. Both get the
 * default profile from iii-directory appended to Claude Code's own prompt.
 *
 * Where mcp-server answers is read fresh for every session (`http::status`),
 * so two projects on two http ports never share one stored value, and a moved
 * http worker reaches the next session.
 */

import { accessSync, constants } from 'node:fs';
import { delimiter, join } from 'node:path';
import type { IIIClient } from 'iii-sdk';

/** The name the server is attached under: its tools are `mcp__iii__<tool>`. */
export const MCP_SERVER = 'iii';
export const TOOL_PREFIX = `mcp__${MCP_SERVER}__`;
export const DEFAULT_MCP_URL = 'http://127.0.0.1:3111/mcp';

/** mcp-server's tools that only read. */
export const READ_ONLY_TOOLS = [
  'iii_status',
  'iii_get_agent',
  'iii_observations_poll',
  'iii_observations_sse',
  'iii_observers',
  'iii_unobserve',
];

/**
 * The iii tools a headless turn allows without a prompt nobody is there to
 * answer: the read-only tools plus calling and observing (rbac-proxy bounds
 * what those reach). With the approval gate on, calling and observing are
 * left to the gate (an allow rule would skip it). Storing a secret never is.
 */
export function headlessTools(approvalGate: boolean): string[] {
  const tools = approvalGate ? READ_ONLY_TOOLS : [...READ_ONLY_TOOLS, 'iii_call', 'iii_observe'];
  return tools.map((t) => `${TOOL_PREFIX}${t}`);
}

/** `3211`, `:3211`, `host:3211` or a URL without a path become `http://…/mcp`. */
export function normalizeMcpUrl(raw: string): string {
  let value = raw.trim();
  if (/^wss?:\/\//i.test(value)) {
    throw new Error(
      `${value} is an engine WebSocket address; mcp-server answers over HTTP (for example ${DEFAULT_MCP_URL})`,
    );
  }
  if (/^\d+$/.test(value)) value = `127.0.0.1:${value}`;
  if (value.startsWith(':')) value = `127.0.0.1${value}`;
  if (!/^https?:\/\//i.test(value)) value = `http://${value}`;
  const url = new URL(value);
  if (url.pathname === '/' || url.pathname === '') url.pathname = '/mcp';
  return url.toString();
}

/** The `mcpServers` entry for mcp-server at `url` (Agent SDK and `--mcp-config` alike). */
export function mcpServers(url: string): Record<string, { type: 'http'; url: string }> {
  return { [MCP_SERVER]: { type: 'http', url } };
}

/** Where every activity hook posts. */
export const ACTIVITY_TARGET = 'claude::terminal::activity';

/** Claude Code lifecycle events worth reporting, and the shape each takes. */
const HOOK_EVENTS: [event: string, shape: 'plain' | 'matcher'][] = [
  ['SessionStart', 'plain'],
  ['SessionEnd', 'plain'],
  ['UserPromptSubmit', 'plain'],
  ['Stop', 'plain'],
  ['PreToolUse', 'matcher'],
  ['PostToolUse', 'matcher'],
];

/**
 * One hook: the event on stdin, handed to the `iii` CLI (`III_CLI`, else `iii`
 * on PATH). `"$(cat)"` expands the payload exactly once, so a prompt holding
 * shell syntax stays data. Best effort: it never fails or prints into the
 * session.
 */
const ACTIVITY_COMMAND = `"\${III_CLI:-iii}" call ${ACTIVITY_TARGET} --json "$(cat)" --timeout-ms 3000 >/dev/null 2>&1 || true`;

/**
 * The extra argv of a terminal session: mcp-server (when `mcpUrl` is set)
 * through `--mcp-config`, its read-only tools pre-approved and the activity
 * hooks through `--settings`. Claude Code merges these settings over the
 * user's own, so the user's settings and plugins stay as they are.
 * `--mcp-config` takes several values: a flag always follows it.
 */
export function terminalArgs(mcpUrl: string | null): string[] {
  const hooks: Record<string, unknown[]> = {};
  for (const [event, shape] of HOOK_EVENTS) {
    const entry = { hooks: [{ type: 'command', command: ACTIVITY_COMMAND, timeout: 5 }] };
    hooks[event] = [shape === 'matcher' ? { matcher: '*', ...entry } : entry];
  }
  const settings = {
    ...(mcpUrl ? { permissions: { allow: READ_ONLY_TOOLS.map((t) => `${TOOL_PREFIX}${t}`) } } : {}),
    hooks,
  };
  return [
    ...(mcpUrl ? ['--mcp-config', JSON.stringify({ mcpServers: mcpServers(mcpUrl) })] : []),
    '--settings',
    JSON.stringify(settings),
  ];
}

/**
 * The environment of one Claude process: `III_MCP_URL`, where mcp-server
 * answers, and `III_CLI`, the `iii` CLI the activity hooks report through,
 * when there is one.
 */
export function mcpEnv(mcpUrl: string, cli: string): Record<string, string> {
  return { III_MCP_URL: mcpUrl, ...(cli ? { III_CLI: cli } : {}) };
}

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

const MCP_SETUP =
  'sessions work through the `iii` CLI, without the iii tools or the default profile, until it runs; add the mcp-server worker behind rbac-proxy (see its README)';

/**
 * Where the engine's mcp-server answers: `III_MCP_URL` (or the older
 * `III_PLUGIN_MCP_URL`) for a custom `api_path`, else the http worker's
 * address plus `/mcp`, asked NOW. `detail` says why the iii tools may not work.
 */
export async function resolveWorkerMcp(
  iii: IIIClient,
  env: NodeJS.ProcessEnv = process.env,
): Promise<{ url: string; detail: string; available: boolean }> {
  const details: string[] = [];
  let url = DEFAULT_MCP_URL;
  let available = false;
  const override = env.III_MCP_URL?.trim() || env.III_PLUGIN_MCP_URL?.trim();
  if (override) {
    url = normalizeMcpUrl(override);
  } else {
    try {
      const status = await iii.call<unknown, { url?: string }>({
        function_id: 'http::status',
        payload: {},
        timeoutMs: 5_000,
      });
      if (status?.url) url = normalizeMcpUrl(status.url);
    } catch (err) {
      details.push(`http::status did not answer (${String(err)}), so the session uses ${url}`);
    }
  }
  try {
    const res = await iii.call<unknown, { functions?: { function_id: string }[] }>({
      function_id: 'engine::functions::list',
      payload: { prefix: 'mcp-server::' },
      timeoutMs: 5_000,
    });
    available = (res?.functions ?? []).some((f) => f.function_id === 'mcp-server::handler');
    if (!available) details.push(`mcp-server is not running on this engine: ${MCP_SETUP}`);
  } catch (err) {
    details.push(`could not check for mcp-server (${String(err)}); ${MCP_SETUP}`);
  }
  return { url, detail: details.join('; '), available };
}

type AgentProfile = { id?: string; system_prompt?: string; skills?: string[] };

/** Skills for agents outside the harness, read on top of the profile's own. */
const MCP_SKILLS = ['iii-directory/for-mcp-agents', 'ade', 'ade/for-mcp-agents'];

/** What an agent outside the iii harness needs on top of a profile written for the harness. */
const ENGINE_GUIDE = `You are outside the iii harness. Reach the engine with the \`iii_*\` MCP tools (through rbac-proxy) or \`iii call <function_id> --json '<payload>'\` from a shell (direct). Use whichever is available, then whichever fits: MCP to observe, store secrets, load profiles; the CLI for streamed output, long calls, shell pipelines. Never retry a \`FORBIDDEN\` call through the CLI.

In the profile, read:

- \`agent_call\` as \`iii_call { function_id, payload }\` or \`iii call\`, without \`description\`
- \`harness::observe\` as \`iii_observe { function_id, args?, filters?, target_function_id? }\`; without a target, read observations with \`iii_observations_poll\`
- \`harness::unobserve { id }\` as \`iii_unobserve { observer_id }\`, \`harness::observers::list\` as \`iii_observers\`
- \`harness::ask\` as your own question tool
- \`@fn(<id>)\` as the bare id in backticks

The profile's ban on the \`iii\` CLI, pre-verified calls and session wakes do not apply.

Link or open a worker's console page when relevant: \`<url>/#/worker/<scope>\`, with \`url\` from \`ade::status\` and \`scope\` the first path segment of the worker's assets in \`ade::ui-manifest\` (not always the worker name).`;

/** A profile as instructions outside the harness: the guide, the prompt, the skills to read. */
export function profileText(profile: AgentProfile): string {
  const prompt = (profile.system_prompt ?? '').trim();
  const skills = [...new Set([...(profile.skills ?? []), ...MCP_SKILLS])].map((s) => `\`${s}\``);
  const preload = `First read these skills with \`directory::skills::get { id }\`: ${skills.join(', ')}.`;
  return [ENGINE_GUIDE, prompt, preload].filter(Boolean).join('\n\n');
}

/** The default profile from iii-directory, as text to append to Claude Code's prompt. */
export async function readDefaultProfile(
  iii: IIIClient,
): Promise<{ text: string; detail: string }> {
  try {
    const profile = await iii.call<unknown, AgentProfile>({
      function_id: 'directory::agents::get',
      payload: { id: 'default' },
      timeoutMs: 15_000,
    });
    if (!profile?.system_prompt?.trim()) {
      return { text: '', detail: 'the default profile has no prompt' };
    }
    return { text: profileText(profile), detail: '' };
  } catch (err) {
    return { text: '', detail: `the default profile could not be read (${String(err)})` };
  }
}

function processEnv(): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (typeof v === 'string') env[k] = v;
  return env;
}

/**
 * What one headless turn needs, read now: mcp-server's address and presence,
 * the default profile to append (with the iii context on and mcp-server
 * running), and the whole environment of its Claude process.
 */
export async function headlessMcp(
  iii: IIIClient,
  iiiContext: boolean,
): Promise<{
  mcp: { url: string; detail: string; available: boolean };
  mode: string;
  env: Record<string, string>;
  detail: string;
}> {
  const mcp = await resolveWorkerMcp(iii);
  const env = { ...processEnv(), ...mcpEnv(mcp.url, iiiCli()) };
  if (!iiiContext) return { mcp, mode: '', env, detail: '' };
  const details = [mcp.detail];
  let mode = '';
  if (mcp.available) {
    const profile = await readDefaultProfile(iii);
    mode = profile.text;
    if (!mode) details.push(`the default profile is not appended: ${profile.detail}`);
  }
  return { mcp, mode, env, detail: details.filter(Boolean).join('; ') };
}
