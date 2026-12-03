/**
 * claude::* function registrations. `claude::run` accepts either a bare
 * `prompt` string or the shared agent entrypoint shape (`messages` array of
 * role/content-block messages), so the acp worker (`--brain-fn claude::run`)
 * or another worker can drive Claude Code unchanged.
 */

import { randomUUID } from 'node:crypto';
import { query, type Options, type PermissionResult } from '@anthropic-ai/claude-agent-sdk';
import type { IIIClient } from 'iii-sdk';
import { z } from 'zod';
import type { Config } from './config.js';
import type { Emit } from './agent-feed.js';
import { hostSpawner } from './host-spawn.js';
import { fetchIiiContext } from './iii-context.js';
import { headlessPlugin } from './iii-plugin/headless.js';
import { pluginLoaded } from './iii-plugin/install.js';
import { headlessTools } from './iii-plugin/shared/mode.js';
import {
  lastAssistant,
  makeAssistantMessage,
  makeFunctionResult,
  mapAssistantContent,
  mapToolResultContent,
  mapUsage,
  type ToolCallIndex,
} from './map.js';
import { listSessions, loadSession, saveSession } from './state.js';
import {
  childSessionOwnership,
  linkChildSession,
  recordTaskOutcome,
  setSessionStatus,
  settleSessionStatus,
  type Ownership,
} from './session-link.js';
import { ChildTranscript, type TurnSink } from './session-writer.js';
import { runTurnSpan } from './trace.js';
import { markHeadless, recordTurn, type TurnSettle } from './turns.js';
import { exec } from './terminal/host.js';
import { type HostPrepared, hostRunner } from './terminal/workspace.js';
import type { AgentMessage, FunctionResultMessage, SessionRecord } from './types.js';

const ContentBlockSchema = z.object({ type: z.string() }).passthrough();
const MessageSchema = z.object({
  role: z.string(),
  content: z.union([z.string(), z.array(ContentBlockSchema)]),
});

const RunPayloadSchema = z.object({
  session_id: z
    .string()
    .optional()
    .describe(
      'iii session id. Choose one to observe its settle before the call, or reuse one to resume that Claude Code conversation. Minted when omitted.',
    ),
  parent_session_id: z
    .string()
    .optional()
    .describe(
      'The session delegating this run. Written to the child session metadata, which is what nests it under its parent in the console — the same link a harness sub-agent carries.',
    ),
  turn_id: z
    .string()
    .min(1)
    .max(200)
    .optional()
    .describe(
      'Names this turn; echoed in its claude_turns settle so an observer registered before the call can filter on it. Minted when omitted.',
    ),
  prompt: z.string().optional().describe('The user prompt for this turn'),
  messages: z
    .array(MessageSchema)
    .optional()
    .describe(
      'Alternative to prompt: role/content messages; the last user entry becomes the prompt',
    ),
  model: z.string().optional().describe('Model id or alias; empty = Claude Code default'),
  cwd: z.string().optional().describe('Working directory the turn runs in'),
  system_prompt: z.string().optional().describe('Replace the Claude Code system prompt'),
  append_system_prompt: z.string().optional().describe('Append to the default system prompt'),
  permission_mode: z
    .enum(['default', 'acceptEdits', 'plan', 'bypassPermissions'])
    .optional()
    .describe('Claude Code permission mode for this turn'),
  allowed_tools: z.array(z.string()).optional().describe('Allow rules, e.g. "Bash(git *)"'),
  disallowed_tools: z.array(z.string()).optional().describe('Deny rules'),
  max_turns: z.number().int().positive().optional().describe('Cap on agentic turns'),
  iii_context: z
    .boolean()
    .optional()
    .describe('Append the iii runtime discovery prompt (engine catalog via the iii CLI)'),
  timeout_ms: z
    .number()
    .int()
    .positive()
    .optional()
    .describe('Reserved for callers; not forwarded'),
  /** Raw Agent SDK options, spread over everything the worker derives.
   *  This is the pure pass-through: any Options field the SDK accepts
   *  (fork_session, include_partial_messages, betas, add dirs, mcp
   *  servers, ...) goes through untouched, camelCase as in the SDK. */
  options: z
    .record(z.string(), z.unknown())
    .optional()
    .describe(
      'Raw Agent SDK options forwarded verbatim (camelCase), e.g. forkSession, includePartialMessages',
    ),
});

export type RunPayload = z.infer<typeof RunPayloadSchema>;
export { RunPayloadSchema };

/**
 * A delegated task. Same shape as a run, except the work is named `task` and
 * required: an orchestrator handing off work has one thing to say, and a
 * sub-agent with no task is a bug rather than an empty turn.
 */
const TaskPayloadSchema = RunPayloadSchema.omit({ prompt: true, messages: true }).extend({
  task: z
    .string()
    .min(1)
    .describe(
      "The child's self-contained goal. It cannot see the caller's context, so name every resource it needs.",
    ),
});

const SessionIdSchema = z.object({
  session_id: z.string().describe('iii session id returned by claude::run / claude::start'),
});

// The registry's publish validator has no `$schema` meta-schema registered, so
// the draft-2020-12 `$schema` key z.toJSONSchema stamps at the root fails
// publish. Strip it; the schema body is what the engine + registry consume.
export function jsonSchema(schema: z.ZodType): Record<string, unknown> {
  const out = z.toJSONSchema(schema) as Record<string, unknown>;
  delete out.$schema;
  return out;
}

const RUN_REQUEST_FORMAT = jsonSchema(RunPayloadSchema);
const SESSION_ID_FORMAT = jsonSchema(SessionIdSchema);
const TASK_REQUEST_FORMAT = jsonSchema(TaskPayloadSchema);

const UsageSchema = z.object({
  input_tokens: z.number(),
  output_tokens: z.number(),
  cache_read_tokens: z.number().optional(),
  cache_write_tokens: z.number().optional(),
});
const SessionRecordSchema = z.object({
  session_id: z.string(),
  claude_session_id: z.string().nullable(),
  cwd: z.string(),
  model: z.string(),
  status: z.enum(['working', 'done', 'error']),
  turns: z.number(),
  total_cost_usd: z.number(),
  usage: UsageSchema.nullable(),
  updated_at_ms: z.number(),
  turn_id: z.string().optional(),
  stop_reason: z.string().optional(),
  bridged: z.boolean().optional(),
});
const RUN_RESPONSE_FORMAT = jsonSchema(
  z.object({
    session_id: z.string(),
    turn_id: z.string().optional(),
    claude_session_id: z.string().nullable().optional(),
    result: z.string().optional(),
    stop_reason: z.string().optional(),
    is_error: z.boolean().optional(),
    num_turns: z.number().optional(),
    total_cost_usd: z.number().optional(),
    usage: UsageSchema.nullable().optional(),
    busy: z.boolean().optional(),
    reason: z.string().optional(),
  }),
);
const START_RESPONSE_FORMAT = jsonSchema(
  z.object({
    session_id: z.string(),
    turn_id: z.string().optional(),
    started: z.boolean(),
    // A follow-up while the previous run is still saving, or while another
    // process has the conversation open: not started.
    busy: z.boolean().optional(),
    reason: z.string().optional(),
  }),
);
const STOP_RESPONSE_FORMAT = jsonSchema(
  z.object({ session_id: z.string(), stopped: z.boolean(), reason: z.string().optional() }),
);
const STATUS_RESPONSE_FORMAT = jsonSchema(
  z.object({ session_id: z.string(), live: z.boolean(), record: SessionRecordSchema.nullable() }),
);
const SESSIONS_RESPONSE_FORMAT = jsonSchema(z.object({ sessions: z.array(SessionRecordSchema) }));

/**
 * A run's slot. `interrupt` is a placeholder until the query exists; a stop
 * that arrives before then sets `stopped`, which the run checks just before
 * creating the query, so the stop is honored rather than lost.
 */
type LiveRun = { interrupt: () => Promise<void>; stopped?: boolean };
const live = new Map<string, LiveRun>();

/** Sessions this worker has run a turn in since it started, kept until the
 *  startup scan ends: that scan must not settle any of them. */
const ranSinceBoot = new Set<string>();
let trackingSinceBoot = true;

/** Whether this worker has run (or is running) a turn in `sessionId` since it started. */
export function ranSinceStart(sessionId: string): boolean {
  return live.has(sessionId) || ranSinceBoot.has(sessionId);
}

/** Whether a run holds `sessionId`'s slot right now. */
export function isLive(sessionId: string): boolean {
  return live.has(sessionId);
}

/** The startup scan is over: stop remembering. */
export function startupScanDone(): void {
  trackingSinceBoot = false;
  ranSinceBoot.clear();
}

/** Best-effort: flip a session record to `error` so a failed background run
 *  never leaves it stuck in `working`. Swallows its own failure. */
async function markSessionError(iii: IIIClient, session_id: string): Promise<void> {
  try {
    const record = await loadSession(iii, session_id);
    if (record && record.status === 'working') {
      record.status = 'error';
      record.updated_at_ms = Date.now();
      await saveSession(iii, record);
    }
  } catch (err) {
    console.error(`failed to mark session ${session_id} error: ${String(err)}`);
  }
}

export function extractPrompt(payload: RunPayload): string {
  if (typeof payload.prompt === 'string') return payload.prompt;
  const users = (payload.messages ?? []).filter((m) => m.role === 'user');
  const last = users[users.length - 1];
  if (!last) throw new Error('claude::run requires `prompt` or a user message in `messages`');
  if (typeof last.content === 'string') return last.content;
  return last.content
    .map((b) => ('text' in b && typeof b.text === 'string' ? b.text : ''))
    .filter(Boolean)
    .join('\n');
}

/** What the Agent SDK is told to run on a bridged turn: `ide` resolves the real `claude`. */
const HOST_BRIDGE_EXECUTABLE = 'claude-host-bridge';

/** The cached prepared terminal host, as the worker holds it. */
export type GetHost = () => HostPrepared;

const UNPREPARED: HostPrepared = {
  home: '',
  executable: '',
  env: {},
  bridge: '',
  detail: 'the terminal host has not been prepared yet',
};

/**
 * Whether Claude Code's transcript of `claudeSessionId` is on the terminal
 * host: a file `<id>.jsonl` in one of the project folders of its config
 * directory. The id goes in as an argument, never as shell text.
 */
async function transcriptOnHost(iii: IIIClient, claudeSessionId: string): Promise<boolean> {
  const script =
    'd="$CLAUDE_CONFIG_DIR"; [ -n "$d" ] || d="$HOME/.claude"; for f in "$d"/projects/*/"$1".jsonl; do [ -f "$f" ] && exit 0; done; exit 1';
  try {
    const found = await exec(iii, 'sh', {
      args: ['-c', script, 'sh', claudeSessionId],
      timeoutMs: 15_000,
    });
    return found.exit_code === 0;
  } catch {
    return false;
  }
}

/**
 * Whether `ide`, which runs a bridged turn's `claude`, is on the bus: its
 * `shell::exec_bg` is registered. Throws an error naming `ide` when not.
 */
async function checkIde(iii: IIIClient): Promise<void> {
  const missing = (why: string) =>
    new Error(
      `host_bridge: the ide worker is not running on this engine, so the turn cannot start on the terminal host (${why})`,
    );
  const info = await iii
    .call<unknown, unknown>({
      function_id: 'engine::functions::info',
      payload: { function_id: 'shell::exec_bg' },
      timeoutMs: 5_000,
    })
    .catch((err: unknown) => {
      throw missing(`shell::exec_bg: ${err instanceof Error ? err.message : String(err)}`);
    });
  if (typeof info !== 'object' || info === null) throw missing('shell::exec_bg is not registered');
}

/**
 * What a bridged turn must have on the terminal host before it starts: `ide`,
 * the host's `claude`, the folder it runs in, and the transcript it resumes.
 * Throws, saying which is missing; checked before `working` is saved.
 */
async function checkBridgedTurn(
  iii: IIIClient,
  host: HostPrepared,
  cwd: string,
  resume: string | undefined,
  resumeWasBridged: boolean,
): Promise<void> {
  await checkIde(iii);
  if (!host.executable) {
    throw new Error(`host_bridge: claude is not available on the terminal host: ${host.detail}`);
  }
  if (cwd) {
    const real = await hostRunner(iii)('pwd', ['-P'], cwd).catch((err) => ({
      stdout: '',
      stderr: String(err),
      exit_code: 1,
    }));
    if (real.exit_code !== 0 || !real.stdout.trim()) {
      throw new Error(
        `host_bridge: the folder ${cwd} is not a directory on the terminal host: ${real.stderr.trim()}`,
      );
    }
  }
  // A turn that ran in this worker keeps its transcript in this worker's
  // home; it is on the host only when this worker is a host process.
  if (resume && !resumeWasBridged && !(await transcriptOnHost(iii, resume))) {
    throw new Error(
      `host_bridge: the transcript of conversation ${resume} is not on the terminal host (it ran in this worker's own environment), so it cannot be resumed there; start a new session, or turn host_bridge off to resume it`,
    );
  }
}

function gatedCanUseTool(iii: IIIClient, session_id: string) {
  return async (toolName: string, input: Record<string, unknown>): Promise<PermissionResult> => {
    try {
      const res = await iii.call<unknown, { decision?: string; behavior?: string }>({
        function_id: 'policy::check_permissions',
        payload: { session_id, function_id: `claude-code::${toolName}`, args: input },
        timeoutMs: 5_000,
      });
      const decision = res?.decision ?? res?.behavior ?? 'deny';
      if (decision === 'allow') return { behavior: 'allow', updatedInput: input };
      return { behavior: 'deny', message: `denied by approval gate (${decision})` };
    } catch {
      return { behavior: 'deny', message: 'approval gate unreachable (fail-closed)' };
    }
  };
}

function callerOptions(payload: RunPayload, cfg: Config): Partial<Options> {
  const opts = { ...(payload.options as Partial<Options> | undefined) };
  if (cfg.approval_gate) {
    // enforcement keys must not shadow the gate
    delete (opts as Record<string, unknown>).canUseTool;
    delete (opts as Record<string, unknown>).permissionMode;
  }
  return opts;
}

/**
 * The Claude session id a turn runs under, known before it starts: the
 * caller's `sessionId` or `resume`, else the stored one it resumes. A fork, or
 * a new session, gets a fresh id passed as `sessionId` (`generated`). With
 * `continue` and nothing to resume, the CLI picks the conversation: no id.
 */
export function headlessId(
  caller: Partial<Options>,
  stored: string | undefined,
): { id?: string; generated?: string } {
  if (caller.sessionId) return { id: caller.sessionId };
  const resume = caller.resume ?? stored;
  if (resume && !caller.forkSession) return { id: resume };
  if (!resume && caller.continue) return {};
  const generated = randomUUID();
  return { id: generated, generated };
}

export async function executeRun(
  iii: IIIClient,
  cfg: Config,
  emit: Emit,
  emitRaw: Emit,
  payload: RunPayload,
  /** Why this turn may not resume its conversation; never rejects. */
  refusal?: Promise<string | undefined>,
  /** The cached prepared terminal host a bridged turn runs on. */
  getHost?: GetHost,
): Promise<Record<string, unknown>> {
  const session_id = payload.session_id ?? randomUUID();
  const turn_id = payload.turn_id ?? randomUUID();
  const prompt = extractPrompt(payload);
  // One live run per session. Reserve the slot atomically: the has-check and
  // the set happen with NO await between them, so two concurrent same-session
  // calls cannot both pass (JS is single-threaded). The handle's interrupt is
  // a no-op placeholder until the real query exists; everything past here runs
  // inside the try/finally below so the slot is always released.
  if (live.has(session_id)) {
    return { session_id, busy: true, reason: 'a run is already active for this session' };
  }
  const handle: LiveRun = {
    interrupt: async () => {
      handle.stopped = true;
    },
  };
  live.set(session_id, handle);
  // With the slot held: a stop meanwhile is honored, and a terminal opening
  // the session meanwhile sees it live.
  const refused = await refusal;
  if (refused) {
    live.delete(session_id);
    return { session_id, busy: true, reason: refused };
  }
  if (trackingSinceBoot) ranSinceBoot.add(session_id);

  let settle: Omit<TurnSettle, 'id' | 'source' | 'turn_id' | 'settled_at_ms'> = {
    status: 'error',
  };
  try {
    // A run that names a parent is a sub-agent: give it a linked session first,
    // because `parent_session_id` only applies on creation, and that link is
    // what nests it in the console. A later turn on the same child (resumed
    // with its session id alone) stays a child.
    const link = payload.parent_session_id
      ? await linkChildSession(iii, {
          sessionId: session_id,
          parentSessionId: payload.parent_session_id,
          task: prompt,
        })
      : undefined;
    // Ownership, not the link's success, decides: `session::ensure` adopts an
    // existing session without comparing owners, but it does answer with the
    // stored metadata — the evidence used first. Only a session this worker
    // created is ever written to.
    let ownership: Ownership =
      link && link.owner !== 'unknown' ? link.owner : await childSessionOwnership(iii, session_id);
    if (ownership === 'child') await setSessionStatus(iii, session_id, 'working');
    // The feeds are a live tape: a window opened after the run has nothing to
    // replay from them. A child's turn is written to session-manager AS IT
    // HAPPENS — the prompt now, each message streaming in place — so the
    // console renders it like any chat, whichever entrypoint started it. When
    // ownership could not be read yet, the writer only keeps the turn and
    // asks again at the end.
    const writer =
      ownership === 'other'
        ? undefined
        : new ChildTranscript(iii, session_id, ownership === 'child', prompt);
    const finish = async (status: 'done' | 'error', reason?: string) => {
      if (!writer) return;
      const written = await writer.finish(async () => {
        ownership = await childSessionOwnership(iii, session_id);
        if (ownership !== 'child') return false;
        await setSessionStatus(iii, session_id, 'working');
        return true;
      });
      if (!written.write) return;
      // Transcript first, status second: the console opens a child on `done`,
      // and a transcript that could not be written whole is never `done`.
      if (written.complete) await settleSessionStatus(iii, session_id, status, reason);
      else {
        await settleSessionStatus(
          iii,
          session_id,
          'error',
          reason ?? 'the transcript could not be saved in full',
        );
      }
    };
    // One turn, one traced scope. The identity keys are the harness's own, so
    // a headless Claude Code turn groups and labels itself in the console's
    // trace views like a native turn — and every call the turn makes inherits
    // them, because baggage propagates across the bus.
    const result = await runTurnSpan(
      'claude::run turn',
      {
        sessionId: session_id,
        turnId: turn_id,
        kind: 'claude.run',
        message: prompt,
      },
      () =>
        runReserved(
          iii,
          cfg,
          emit,
          emitRaw,
          { ...payload, turn_id },
          session_id,
          prompt,
          handle,
          writer,
          getHost,
        ),
    ).catch(async (err) => {
      writer?.note('error', String(err));
      await finish('error', String(err));
      throw err;
    });
    const stop = String(result.stop_reason ?? 'end');
    const said =
      typeof result.result === 'string' && result.result
        ? result.result
        : `Claude Code stopped: ${stop}`;
    // A turn that hit a cap or failed ends with how it ended: entries already
    // written cannot have their stop reason rewritten.
    if (stop !== 'end') writer?.note(stop, said);
    await finish(
      result.is_error === true ? 'error' : 'done',
      result.is_error === true ? said : stop === 'interrupted' ? 'stopped' : undefined,
    );
    const stopped = stop === 'interrupted';
    settle = {
      status: stopped ? 'stopped' : result.is_error === true ? 'error' : 'completed',
      stop_reason: stop,
      ...(typeof result.claude_session_id === 'string'
        ? { claude_session_id: result.claude_session_id }
        : {}),
      ...(typeof result.result === 'string' ? { result: result.result } : {}),
      ...(!stopped && result.is_error === true ? { error: said } : {}),
    };
    return { ...result, turn_id };
  } catch (err) {
    settle = { status: 'error', error: String(err) };
    throw err;
  } finally {
    if (live.get(session_id) === handle) live.delete(session_id);
    // Last, after the final status and the slot: an observer woken by it can
    // start the next turn on this session at once.
    await recordTurn(iii, {
      id: session_id,
      source: 'run',
      turn_id,
      ...settle,
      settled_at_ms: Date.now(),
    });
  }
}

function publishing(feed: Emit, name: string): Emit {
  return async (sessionId, event) => {
    try {
      await feed(sessionId, event);
    } catch (err) {
      console.warn(`claude-code: ${name} delivery failed for ${sessionId}: ${String(err)}`);
    }
  };
}

async function runReserved(
  iii: IIIClient,
  cfg: Config,
  emit: Emit,
  emitRaw: Emit,
  payload: RunPayload,
  session_id: string,
  prompt: string,
  handle: LiveRun,
  sink?: TurnSink,
  getHost?: GetHost,
): Promise<Record<string, unknown>> {
  const prior = await loadSession(iii, session_id);
  const d = cfg.defaults;
  // A feed is a live view: one that cannot deliver must never end the turn or
  // cost the child transcript a message.
  const agentFeed = publishing(emit, 'claude::on-agent-event');
  const rawFeed = publishing(emitRaw, 'claude::on-raw-event');

  const record: SessionRecord = prior ?? {
    session_id,
    claude_session_id: null,
    cwd: payload.cwd ?? d.cwd,
    model: payload.model ?? d.model,
    status: 'working',
    turns: 0,
    total_cost_usd: 0,
    usage: null,
    updated_at_ms: Date.now(),
  };
  if (payload.cwd) record.cwd = payload.cwd;
  if (payload.model) record.model = payload.model;

  // Bridged: the turn's Claude process runs on the terminal host, so what it
  // needs there is checked first, before anything is saved as `working`. A
  // caller's own `options.resume` replaces the stored id and is its own call.
  const host = cfg.host_bridge ? (getHost?.() ?? UNPREPARED) : undefined;
  if (host) {
    const callerResume = (payload.options as Partial<Options> | undefined)?.resume;
    const stored = callerResume ? undefined : (prior?.claude_session_id ?? undefined);
    await checkBridgedTurn(iii, host, record.cwd, stored, prior?.bridged === true);
  }

  const userAppend = payload.append_system_prompt ?? d.append_system_prompt;
  // The iii context comes from the `iii-directory` worker, which owns it: this
  // worker keeps no copy of the prompt or of the skills index.
  const iiiContext = payload.iii_context ?? cfg.iii_context;
  const context = iiiContext ? await fetchIiiContext(iii) : null;
  // The published `iii` plugin, installed in the folder the turn runs in when
  // it is not (iii-plugin/headless.ts), and the turn's environment read now:
  // III_MCP_URL (the http worker's current address plus /mcp) and III_CLI.
  const plugin = await headlessPlugin(iii, cfg, record.cwd, iiiContext, host);
  if (plugin.detail) console.warn(`claude-code: ${plugin.detail}`);
  const loaded = pluginLoaded(plugin.status);
  const withMcp = plugin.mcp.available;
  {
    // default-mcp is appended to Claude Code's own system prompt: an agent
    // (`--agent`) would replace it, and with it Claude Code's operating rules.
    // The runtime text teaches the `iii` CLI as the only way in: with
    // mcp-server, default-mcp and the iii tools take its place.
    const runtime = iiiContext && withMcp ? '' : (context?.text ?? '');
    const caller = callerOptions(payload, cfg);
    const own = headlessId(caller, prior?.claude_session_id ?? undefined);
    const append = [runtime, plugin.mode, userAppend].filter(Boolean).join('\n\n');
    const options: Options = {
      env: plugin.env,
      ...(record.model ? { model: record.model } : {}),
      ...(record.cwd ? { cwd: record.cwd } : {}),
      ...(prior?.claude_session_id ? { resume: prior.claude_session_id } : {}),
      maxTurns: payload.max_turns ?? d.max_turns,
      // with the approval gate on, the operator wants every tool call routed
      // through canUseTool; bypassPermissions skips it, so the gate forces a
      // mode that keeps canUseTool authoritative regardless of the caller
      permissionMode: cfg.approval_gate
        ? 'default'
        : (payload.permission_mode ?? d.permission_mode),
      allowedTools: [
        ...(payload.allowed_tools ?? d.allowed_tools),
        // the iii context teaches discovery through the CLI; the matching
        // allow rule is what lets those calls run headless
        ...(iiiContext ? ['Bash(iii *)'] : []),
        // With mcp-server, the iii tools run without a prompt nobody would
        // answer: rbac-proxy is what bounds them.
        ...(iiiContext && withMcp ? headlessTools(cfg.approval_gate) : []),
      ],
      disallowedTools: payload.disallowed_tools ?? d.disallowed_tools,
      systemPrompt: payload.system_prompt
        ? payload.system_prompt
        : { type: 'preset', preset: 'claude_code', ...(append ? { append } : {}) },
      // The plugin is installed in the folder's local settings: read them
      // only when it is there, so a turn without it reads no settings.
      settingSources: loaded ? ['local'] : [],
      ...(cfg.claude_executable ? { pathToClaudeCodeExecutable: cfg.claude_executable } : {}),
      // A child session renders its turn live: ask for the stream. Before the
      // caller's options, so a caller can still turn it off.
      ...(sink?.streaming ? { includePartialMessages: true } : {}),
      ...caller,
      // Never one the caller set: `own.generated` is only made when it did not.
      ...(own.generated ? { sessionId: own.generated } : {}),
      // After the caller's options: they are spread over the worker's own
      // executable path and would replace this one too. The path only has to
      // be non-empty and without a script suffix; the spawner never runs it.
      ...(cfg.host_bridge
        ? {
            spawnClaudeCodeProcess: hostSpawner(iii, host?.executable),
            pathToClaudeCodeExecutable: HOST_BRIDGE_EXECUTABLE,
          }
        : {}),
      ...(cfg.approval_gate ? { canUseTool: gatedCanUseTool(iii, session_id) } : {}),
    };

    // A stop that arrived during setup: start no query. The turn ends like an
    // interrupted one (stop_reason `interrupted`, not an error). No await sits
    // between this check and the handle's promotion, so no stop slips between.
    const stoppedEarly = handle.stopped === true;
    // Marked before the process starts: its first hook can arrive before the
    // init message, and must not read as a terminal session.
    if (own.id) markHeadless(own.id);
    const q = stoppedEarly ? null : query({ prompt, options });
    /** The turn's result has arrived: the SDK closes the process's input with it. */
    let outcomeSeen = false;
    /** A stop ended the process after its result, while it was still running. */
    let cutAfterOutcome = false;
    // promote the placeholder to the real interrupt now that the query exists.
    // Its answer is discarded on purpose: a caller of `claude::stop` learns
    // whether a run WAS live from the stop response, and the SDK's control
    // reply adds nothing a caller can act on.
    if (q) {
      handle.interrupt = async () => {
        // After the result an interrupt cannot reach the process, whose input
        // is closed, and its answer never comes; a background task can keep
        // the process, and with it this run, alive for long. End it instead.
        if (outcomeSeen) {
          cutAfterOutcome = true;
          q.close();
          return;
        }
        await q.interrupt();
      };
    }

    // persist `working` only once the query + live handle exist, so a throw
    // during setup never leaves the record stuck in `working`
    record.status = 'working';
    record.turn_id = payload.turn_id;
    // Where this turn's transcript is written: a later bridged turn resumes it
    // only from the host.
    if (host) record.bridged = true;
    else if (record.bridged) record.bridged = false;
    // The listing skips the host's own row for this conversation only once the
    // record names it. A turn that sends no init message gets the stored id
    // back at its end: its process may never have written this one.
    const storedId = record.claude_session_id;
    let initSeen = false;
    if (own.id) record.claude_session_id = own.id;
    record.updated_at_ms = Date.now();
    await saveSession(iii, record);

    const transcript: AgentMessage[] = [];
    const pendingResults: FunctionResultMessage[] = [];
    const calls: ToolCallIndex = new Map();
    let resultText = '';
    let stopReason = 'end';
    let isError = false;
    /** Whether a claude::stop had landed when the turn's outcome arrived: a
     *  stop after an SDK error result must not hide that failure. */
    let stoppedAtOutcome = false;

    if (stoppedEarly) {
      stopReason = 'interrupted';
      resultText = 'Stopped before the turn started.';
    }
    try {
      for await (const msg of q ?? []) {
        // The child transcript sees every event before the feeds or the record
        // do, so neither failing can lose what the turn produced.
        if (msg.type === 'stream_event') sink?.streamEvent((msg as { event?: unknown }).event);
        if (msg.type === 'result') {
          stoppedAtOutcome = handle.stopped === true;
          outcomeSeen = true;
        }
        await rawFeed(session_id, msg);
        if (msg.type === 'system' && msg.subtype === 'init') {
          markHeadless(msg.session_id);
          initSeen = true;
          record.claude_session_id = msg.session_id;
          await saveSession(iii, record);
        } else if (msg.type === 'assistant') {
          const usage = mapUsage(msg.message.usage);
          const content = mapAssistantContent(msg.message.content as never, calls);
          const assistant = makeAssistantMessage(content, msg.message.model ?? record.model, usage);
          sink?.assistant(
            (msg.message as { id?: string }).id,
            content,
            msg.message.model ?? record.model,
            usage,
          );
          transcript.push(assistant);
          await agentFeed(session_id, { type: 'message_complete', message: assistant });
          for (const block of content) {
            if (block.type === 'function_call') {
              await agentFeed(session_id, {
                type: 'function_execution_start',
                function_call_id: block.id,
                function_id: block.function_id,
                args: block.arguments,
              });
            }
          }
        } else if (msg.type === 'user') {
          const blocks = Array.isArray(msg.message.content) ? msg.message.content : [];
          for (const b of blocks as unknown as Array<Record<string, unknown>>) {
            if (b.type !== 'tool_result') continue;
            const callId = String(b.tool_use_id ?? '');
            const call = calls.get(callId);
            const content = mapToolResultContent(b.content);
            const fr = makeFunctionResult(
              callId,
              call?.function_id ?? 'claude-code::unknown',
              content,
              b.is_error === true,
            );
            sink?.functionResult(fr);
            transcript.push(fr);
            pendingResults.push(fr);
            await agentFeed(session_id, {
              type: 'function_execution_end',
              function_call_id: callId,
              function_id: fr.function_id,
              result: { content, details: null },
              is_error: fr.is_error,
              duration_ms: call ? Date.now() - call.started_at : 0,
            });
          }
        } else if (msg.type === 'result') {
          if (msg.session_id) initSeen = true;
          record.claude_session_id = msg.session_id ?? record.claude_session_id;
          record.turns += msg.num_turns ?? 1;
          record.total_cost_usd += msg.total_cost_usd ?? 0;
          record.usage = mapUsage(msg.usage);
          isError = msg.is_error === true;
          stopReason = msg.subtype === 'success' ? 'end' : msg.subtype;
          // A failed result may carry its reason only in `errors`.
          resultText =
            'result' in msg && typeof msg.result === 'string' && msg.result
              ? msg.result
              : 'errors' in msg && Array.isArray(msg.errors) && msg.errors.length
                ? msg.errors.map(String).join('; ')
                : '';
        }
      }
    } catch (err) {
      // Ending the process after its result may end the stream with an error:
      // the turn's outcome is the result it already gave.
      if (!cutAfterOutcome) {
        stoppedAtOutcome = handle.stopped === true;
        isError = true;
        stopReason = 'error';
        resultText = String(err);
      }
    }
    // A requested stop: the interrupted query answers with an error result (or
    // throws), which is how it was stopped, not a failure. A turn that finished
    // before the stop landed keeps its own outcome.
    if (stoppedAtOutcome && !stoppedEarly && (isError || stopReason !== 'end')) {
      isError = false;
      stopReason = 'interrupted';
      resultText = 'Stopped by claude::stop.';
    } else if (cutAfterOutcome && !isError && stopReason === 'end') {
      // The stop ended what the process still ran after a good result: the
      // turn keeps its reply and says it was stopped. A failed one keeps its
      // failure.
      stopReason = 'interrupted';
    }
    // slot release is handled by executeRun's finally (covers setup throws too)

    if (!initSeen) record.claude_session_id = storedId;
    record.status = isError ? 'error' : 'done';
    record.stop_reason = stopReason;
    record.updated_at_ms = Date.now();
    await saveSession(iii, record);

    if (transcript.length === 0) {
      const closing = makeAssistantMessage(
        [{ type: 'text', text: resultText }],
        record.model,
        record.usage,
        stopReason,
      );
      sink?.terminal(closing);
      transcript.push(closing);
    }
    await agentFeed(session_id, {
      type: 'turn_end',
      message: lastAssistant(transcript),
      function_results: pendingResults,
    });
    await agentFeed(session_id, { type: 'agent_end', messages: transcript });

    return {
      session_id,
      claude_session_id: record.claude_session_id,
      result: resultText,
      stop_reason: stopReason,
      is_error: isError,
      num_turns: record.turns,
      total_cost_usd: record.total_cost_usd,
      usage: record.usage,
    };
  }
}

export function register(
  iii: IIIClient,
  getCfg: () => Config,
  emit: Emit,
  emitRaw: Emit,
  heldElsewhere: (claudeSessionId: string) => Promise<boolean> = async () => false,
  /** The cached prepared terminal host (`index.ts`), read by bridged turns. */
  getHost?: GetHost,
): void {
  // A turn resumes its conversation beside any process that has it open, and
  // both would write one transcript. `live` only knows the runs of this worker.
  const refuse = async (session_id: string | undefined, options: RunPayload['options']) => {
    if (!session_id || options?.resume || options?.forkSession) return undefined;
    try {
      const record = await loadSession(iii, session_id);
      if (record?.claude_session_id && (await heldElsewhere(record.claude_session_id))) {
        return 'the conversation is open in another process, such as a terminal; exit Claude there, or pass options.forkSession: true to continue in a copy';
      }
    } catch (err) {
      console.warn(`claude-code: could not check who has ${session_id} open: ${String(err)}`);
    }
    return undefined;
  };

  iii.registerFunction(
    'claude::run',
    async (payload: unknown) => {
      const parsed = RunPayloadSchema.parse(payload ?? {});
      const refusal = refuse(parsed.session_id, parsed.options);
      return executeRun(iii, getCfg(), emit, emitRaw, parsed, refusal, getHost);
    },
    {
      description:
        'Run one Claude Code turn and wait for the result. Accepts `prompt` or a `messages` array plus a raw SDK `options` pass-through; publishes raw Claude Code messages on claude::on-raw-event and AgentEvent frames on claude::on-agent-event (observe with args { session_id }), writes the turn settle to state scope `claude_turns` (key: session_id), and returns {session_id, turn_id, result, usage, total_cost_usd}.',
      request_format: RUN_REQUEST_FORMAT,
      response_format: RUN_RESPONSE_FORMAT,
    },
  );

  iii.registerFunction(
    'claude::start',
    async (payload: unknown) => {
      const parsed = RunPayloadSchema.parse(payload ?? {});
      const session_id = parsed.session_id ?? randomUUID();
      const turn_id = parsed.turn_id ?? randomUUID();
      // Refuse here, not in the background: a busy result from executeRun
      // would be discarded and the caller told `started: true` for a prompt
      // that never runs (a follow-up sent on `agent_end` lands in the window
      // where the previous turn is still writing its transcript).
      if (live.has(session_id)) {
        return {
          session_id,
          started: false,
          busy: true,
          reason: 'a run is already active for this session',
        };
      }
      const refusal = refuse(parsed.session_id, parsed.options);
      const run: RunPayload = { ...parsed, session_id, turn_id };
      void executeRun(iii, getCfg(), emit, emitRaw, run, refusal, getHost).catch(async (err) => {
        console.error(`claude::start background run failed for ${session_id}: ${String(err)}`);
        // never leave the record stuck in `working`: a failure inside the
        // turn's own terminal save lands here, so mark it error best-effort
        await markSessionError(iii, session_id);
      });
      const reason = await refusal;
      if (reason) return { session_id, started: false, busy: true, reason };
      return { session_id, turn_id, started: true };
    },
    {
      description:
        'Start a Claude Code turn and return immediately with {session_id, turn_id}; observe claude::on-agent-event with args { session_id } for progress. To be woken when it ends: choose a session_id and a turn_id, observe state::on-changed with filters { "input.scope": { "$eq": "claude_turns" }, "input.key": { "$eq": session_id }, "input.new_value.turn_id": { "$eq": turn_id } } BEFORE calling, then pass both ids here. An id you leave out is minted, and that observer never fires. The event\'s new_value is the settle: status, result, error.',
      request_format: RUN_REQUEST_FORMAT,
      response_format: START_RESPONSE_FORMAT,
    },
  );

  // The sub-agent entrypoint an orchestrator hands work to without waiting: a
  // call (or an observer targeting this id) delivers a task, the ids come back
  // at once, and the outcome arrives the way a harness sub-agent's does — on
  // `claude::on-agent-event`, in the child session, never as a return value
  // the caller waits for.
  iii.registerFunction(
    'claude::task',
    async (payload: unknown) => {
      const parsed = TaskPayloadSchema.parse(payload ?? {});
      const session_id = parsed.session_id ?? randomUUID();
      const turn_id = parsed.turn_id ?? randomUUID();
      if (live.has(session_id)) {
        return {
          session_id,
          started: false,
          busy: true,
          reason: 'a run is already active for this session',
        };
      }
      const run: RunPayload = {
        ...parsed,
        session_id,
        turn_id,
        prompt: parsed.task,
      };
      // Fire-and-forget, and REACTIVE: the caller is not held open for the
      // length of an agent run. When the task settles, its outcome is written
      // to state under `agent_tasks/<session id>`, which is what an
      // orchestrator observes (`state::on-changed`) and gets woken by — the same
      // shape a harness sub-agent uses, with no polling and no blocking call.
      // The transcript itself is persisted by executeRun, like any linked run.
      const refusal = refuse(parsed.session_id, parsed.options);
      void executeRun(iii, getCfg(), emit, emitRaw, run, refusal, getHost)
        .then(async (result) => {
          // Refused, as answered below: no task ran, so there is no outcome.
          if (result.busy === true) return;
          // An SDK error result resolves normally: the outcome follows it,
          // since the orchestrator reads this record as the task's outcome.
          const text = typeof result.result === 'string' ? result.result : undefined;
          const failed = result.is_error === true;
          await recordTaskOutcome(iii, {
            session_id,
            parent_session_id: parsed.parent_session_id,
            agent: 'claude-code',
            task: parsed.task,
            status: failed ? 'error' : 'done',
            ...(failed
              ? { error: text || `Claude Code stopped: ${String(result.stop_reason ?? 'error')}` }
              : { result: text }),
            updated_at_ms: Date.now(),
          });
        })
        .catch(async (err) => {
          console.error(`claude::task background run failed for ${session_id}: ${String(err)}`);
          await markSessionError(iii, session_id);
          await recordTaskOutcome(iii, {
            session_id,
            parent_session_id: parsed.parent_session_id,
            agent: 'claude-code',
            task: parsed.task,
            status: 'error',
            error: String(err),
            updated_at_ms: Date.now(),
          });
        });
      const reason = await refusal;
      if (reason) return { session_id, started: false, busy: true, reason };
      return { session_id, turn_id, started: true };
    },
    {
      description:
        'Delegate one task to Claude Code and return its session id and turn id immediately — the sub-agent shape: it never parks the caller. To be woken when it ends: choose a session_id and a turn_id, observe state::on-changed with filters { "input.scope": { "$eq": "claude_turns" }, "input.key": { "$eq": session_id }, "input.new_value.turn_id": { "$eq": turn_id } } BEFORE calling, then pass both ids here with the task. An id you leave out is minted, and that observer never fires. The event\'s new_value is the settle: status, result, error; a worker restart settles it too. Progress arrives on claude::on-agent-event (observe with args { session_id }). Pass `parent_session_id` to nest the child under the session that delegated it.',
      request_format: TASK_REQUEST_FORMAT,
      response_format: START_RESPONSE_FORMAT,
    },
  );

  iii.registerFunction(
    'claude::stop',
    async (payload: unknown) => {
      const { session_id } = SessionIdSchema.parse(payload ?? {});
      const run = live.get(session_id);
      if (!run) return { session_id, stopped: false, reason: 'no live run' };
      // Marked first: the run reads it to tell a requested stop from a failure.
      run.stopped = true;
      await run.interrupt();
      return { session_id, stopped: true };
    },
    {
      description: 'Stop a live Claude Code run for a session.',
      request_format: SESSION_ID_FORMAT,
      response_format: STOP_RESPONSE_FORMAT,
    },
  );

  iii.registerFunction(
    'claude::status',
    async (payload: unknown) => {
      const { session_id } = SessionIdSchema.parse(payload ?? {});
      const record = await loadSession(iii, session_id);
      return { session_id, live: live.has(session_id), record };
    },
    {
      description: 'Check the status of a Claude Code session.',
      request_format: SESSION_ID_FORMAT,
      response_format: STATUS_RESPONSE_FORMAT,
    },
  );

  iii.registerFunction(
    'claude::sessions::list',
    async () => ({ sessions: await listSessions(iii) }),
    {
      description: 'List every Claude Code session this worker has run.',
      request_format: { type: 'object', properties: {} },
      response_format: SESSIONS_RESPONSE_FORMAT,
    },
  );
}
