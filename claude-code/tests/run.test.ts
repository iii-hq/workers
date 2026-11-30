import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@anthropic-ai/claude-agent-sdk', () => ({ query: vi.fn() }));

import { query } from '@anthropic-ai/claude-agent-sdk';
import { loadConfig, type Config } from '../src/config.js';
import { ON_AGENT_EVENT_FN, ON_RAW_EVENT_FN, registerAgentFeeds } from '../src/agent-feed.js';
import { localRun } from '../src/iii-plugin/local-run.js';
import { executeRun, RunPayloadSchema, register } from '../src/run.js';
import type { HostPrepared } from '../src/terminal/workspace.js';
import { fakeClaude } from './_helpers/fake-claude.js';
import { type FakeIii, fakeIii } from './_helpers/fake-iii.js';
import {
  assistantMsg,
  fullTurn,
  initMsg,
  resultMsg,
  scriptedQuery,
  toolResultMsg,
  type QueryCapture,
} from './_helpers/fake-query.js';

const queryMock = vi.mocked(query);

/** Both feeds, with an observer of each for `session_id`. */
async function observedFeeds(fake: FakeIii, session_id = 's1') {
  const feeds = registerAgentFeeds(fake.iii);
  await fake.observeFeed(ON_AGENT_EVENT_FN, session_id);
  await fake.observeFeed(ON_RAW_EVENT_FN, session_id);
  return feeds;
}

async function baseConfig(): Promise<Config> {
  return loadConfig('/nonexistent/config.yaml');
}

/** The engine answers like one running mcp-server behind the http worker. */
function withMcpServer(fake: FakeIii): void {
  const realCall = fake.iii.call.bind(fake.iii);
  (fake.iii as { call: unknown }).call = async (req: { function_id: string }) => {
    if (req.function_id === 'http::status') return { url: 'http://127.0.0.1:3111' };
    if (req.function_id === 'engine::functions::list')
      return { functions: [{ function_id: 'mcp-server::handler' }] };
    return realCall(req as never);
  };
}

/** Where `ide` runs a command that names no folder. */
const IDE_DEFAULT = '/ide/default';

/** The cached prepared terminal host a bridged turn reads. */
const HOST: HostPrepared = {
  home: '/ide/default/claude-code',
  executable: '/Users/op/.local/bin/claude',
  env: { III_URL: 'ws://127.0.0.1:49134', COLORFGBG: '15;0', USER: 'op', LOGNAME: 'op' },
  bridge: '/Users/op/.local/bin/iii',
  detail: '',
};

type HostScript = {
  /** Folders that do not exist on the host. */
  missing?: string[];
  /** Claude Code conversations whose transcript is on the host. */
  transcripts?: string[];
};

/**
 * The terminal host behind `ide`: `shell::exec` runs a fake Claude CLI there
 * (`iii@iii` installed for the user), and the transcript probe (`sh -c ...
 * <id>`) finds the conversations the script names.
 */
function onHost(fake: FakeIii, script: HostScript = {}) {
  const claude = fakeClaude({ installs: [{ id: 'iii@iii', scope: 'user', enabled: true }] });
  for (const folder of script.missing ?? []) claude.missing.add(folder);
  const execs: Array<Record<string, unknown>> = [];
  const realCall = fake.iii.call.bind(fake.iii);
  (fake.iii as { call: unknown }).call = async (req: {
    function_id: string;
    payload: Record<string, unknown>;
  }) => {
    // `ide` is on the bus: a bridged turn checks for its `shell::exec_bg` first.
    if (
      req.function_id === 'engine::functions::info' &&
      req.payload.function_id === 'shell::exec_bg'
    )
      return { function_id: 'shell::exec_bg' };
    if (req.function_id !== 'shell::exec') return realCall(req as never);
    const payload = req.payload;
    execs.push(payload);
    const args = (payload.args as string[] | undefined) ?? [];
    if (payload.command === 'sh') {
      const found = (script.transcripts ?? []).includes(args[args.length - 1] ?? '');
      return { stdout: '', stderr: '', exit_code: found ? 0 : 1 };
    }
    const cwd = typeof payload.cwd === 'string' ? payload.cwd : IDE_DEFAULT;
    return claude.run(String(payload.command), args, cwd);
  };
  return { claude, execs };
}

async function runTurn(
  payload: Record<string, unknown>,
  messages: Array<Record<string, unknown>> = fullTurn,
  cfgOverrides: Partial<Config> = {},
  mcpServer = false,
) {
  const fake = fakeIii();
  if (mcpServer) withMcpServer(fake);
  if (cfgOverrides.host_bridge) onHost(fake);
  const cfg = { ...(await baseConfig()), ...cfgOverrides };
  const capture: QueryCapture = { interrupted: false };
  queryMock.mockImplementation(scriptedQuery(messages, capture) as never);
  const feeds = await observedFeeds(fake, String(payload.session_id ?? 's1'));
  const emit = feeds.agent.emit;
  const emitRaw = feeds.raw.emit;
  const result = await executeRun(
    fake.iii,
    cfg,
    emit,
    emitRaw,
    RunPayloadSchema.parse(payload),
    undefined,
    () => HOST,
  );
  return { fake, capture, result };
}

beforeEach(() => {
  queryMock.mockReset();
});

describe('executeRun', () => {
  it('releases the live slot even when the working-save rejects (no stuck busy)', async () => {
    const fake = fakeIii();
    const cfg = await baseConfig();
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
    // make every state::set reject — the working-save during setup throws
    const realCall = fake.iii.call.bind(fake.iii);
    (fake.iii as { call: unknown }).call = async (req: { function_id: string }) => {
      if (req.function_id === 'state::set') throw new Error('store down');
      return realCall(req as never);
    };
    const emit = (await observedFeeds(fake)).agent.emit;
    await executeRun(
      fake.iii,
      cfg,
      emit,
      emit,
      RunPayloadSchema.parse({ prompt: 'x', session_id: 'leak-1' }),
    ).catch(() => {});
    // slot must be free — a second run is not falsely "busy"
    const second = (await executeRun(
      fake.iii,
      cfg,
      emit,
      emit,
      RunPayloadSchema.parse({ prompt: 'x', session_id: 'leak-1' }),
    ).catch(() => ({ busy: undefined }))) as Record<string, unknown>;
    expect(second.busy).not.toBe(true);
  });

  it('returns the result with mapped usage and cost', async () => {
    const { result } = await runTurn({ prompt: 'do it', session_id: 's1' });
    expect(result).toMatchObject({
      session_id: 's1',
      claude_session_id: 'cs-1',
      result: 'done',
      stop_reason: 'end',
      is_error: false,
      num_turns: 2,
      total_cost_usd: 0.01,
      usage: { input_tokens: 5, output_tokens: 2 },
    });
  });

  it('persists the session record working then done with the Claude session id', async () => {
    const { fake } = await runTurn({ prompt: 'x', session_id: 's1' });
    const sets = fake.calls.filter(
      (c) =>
        c.function_id === 'state::set' &&
        (c.payload as { scope?: string }).scope === 'claude_sessions',
    );
    const statuses = sets.map((c) => (c.payload.value as { status: string }).status);
    expect(statuses[0]).toBe('working');
    expect(statuses[statuses.length - 1]).toBe('done');
    const final = sets[sets.length - 1].payload.value as Record<string, unknown>;
    expect(final.claude_session_id).toBe('cs-1');
    expect(final.total_cost_usd).toBe(0.01);
  });

  it('mirrors every SDK message verbatim onto claude::on-raw-event', async () => {
    const { fake } = await runTurn({ prompt: 'x', session_id: 's1' });
    const raw = fake.feedFrames(ON_RAW_EVENT_FN).map((f) => f.event);
    expect(raw).toEqual(fullTurn);
    const sessionIds = fake.feedFrames(ON_RAW_EVENT_FN).map((f) => f.session_id);
    expect(new Set(sessionIds)).toEqual(new Set(['s1']));
  });

  it('emits the translated AgentEvent sequence on claude::on-agent-event', async () => {
    const { fake } = await runTurn({ prompt: 'x', session_id: 's1' });
    const types = fake.feedFrames(ON_AGENT_EVENT_FN).map((f) => (f.event as { type: string }).type);
    expect(types).toEqual([
      'message_complete',
      'function_execution_start',
      'function_execution_end',
      'turn_end',
      'agent_end',
    ]);
    const [start, end] = fake
      .feedFrames(ON_AGENT_EVENT_FN)
      .map((f) => f.event as Record<string, unknown>)
      .filter((d) => String(d.type).startsWith('function_execution'));
    expect(start).toMatchObject({
      function_call_id: 'toolu_1',
      function_id: 'claude-code::Bash',
      args: { command: 'ls' },
    });
    expect(end).toMatchObject({ function_call_id: 'toolu_1', is_error: false });
  });

  it('appends the iii runtime context to the system prompt by default', async () => {
    const { capture } = await runTurn({ prompt: 'x', session_id: 's1' });
    const sp = capture.options?.systemPrompt as { type: string; append?: string };
    expect(sp.type).toBe('preset');
    expect(sp.append).toContain('# iii runtime');
    expect(sp.append).toContain('iii call engine::functions::list');
    expect(capture.options?.allowedTools).toContain('Bash(iii *)');
  });

  it('stacks the iii context with a user append', async () => {
    const { capture } = await runTurn({
      prompt: 'x',
      session_id: 's1',
      append_system_prompt: 'house rules',
    });
    const sp = capture.options?.systemPrompt as { type: string; append?: string };
    expect(sp.append).toContain('# iii runtime');
    expect(sp.append).toContain('house rules');
    expect(sp.append?.indexOf('# iii runtime')).toBeLessThan(
      sp.append?.indexOf('house rules') ?? -1,
    );
  });

  it('config-level iii_context: false disables the block for every turn', async () => {
    const { capture } = await runTurn({ prompt: 'x', session_id: 's1' }, fullTurn, {
      iii_context: false,
    });
    const sp = capture.options?.systemPrompt as { type: string; append?: string };
    expect(sp.append).toBeUndefined();
    expect(capture.options?.allowedTools).not.toContain('Bash(iii *)');
  });

  it('omits the iii context when disabled per turn and keeps the user append', async () => {
    const { capture } = await runTurn({
      prompt: 'x',
      session_id: 's1',
      iii_context: false,
      append_system_prompt: 'house rules',
    });
    const sp = capture.options?.systemPrompt as { type: string; append?: string };
    expect(sp.append).toBe('house rules');
    expect(capture.options?.allowedTools).not.toContain('Bash(iii *)');
  });

  it('installs the published plugin in the folder the turn runs in, and passes no plugin copy', async () => {
    const claude = fakeClaude();
    vi.mocked(localRun).mockImplementation(claude.run);
    const { capture } = await runTurn({ prompt: 'x', session_id: 's1', cwd: '/repo/a' });
    expect(capture.options?.plugins).toBeUndefined();
    expect(claude.claudeCalls()).toContain('plugin install iii@iii --scope local --json');
    expect(claude.installs).toEqual([
      { id: 'iii@iii', scope: 'local', enabled: true, projectPath: '/repo/a', version: '0.4.0' },
    ]);
    // The install is in the folder's local settings: the turn has to read them.
    expect(capture.options?.settingSources).toEqual(['local']);
  });

  it('leaves a folder whose plugin is installed and enabled alone', async () => {
    const claude = fakeClaude({
      installs: [{ id: 'iii@iii', scope: 'local', enabled: true, projectPath: '/repo/a' }],
    });
    vi.mocked(localRun).mockImplementation(claude.run);
    await runTurn({ prompt: 'x', session_id: 's1', cwd: '/repo/a' });
    expect(claude.claudeCalls()).toEqual([
      'plugin marketplace list --json',
      'plugin marketplace update iii',
      'plugin list --json',
      'plugin update iii@iii --scope local --json',
    ]);
    expect(claude.installs).toHaveLength(1);
  });

  it('checks the folder a turn without cwd runs in: the worker process folder', async () => {
    const claude = fakeClaude();
    vi.mocked(localRun).mockImplementation(claude.run);
    await runTurn({ prompt: 'x', session_id: 's1' });
    expect(claude.installs[0]?.projectPath).toBe(process.cwd());
  });

  it('uses the configured claude binary for the plugin commands', async () => {
    const claude = fakeClaude();
    vi.mocked(localRun).mockImplementation(claude.run);
    await runTurn({ prompt: 'x', session_id: 's1', cwd: '/repo/a' }, fullTurn, {
      claude_executable: '/usr/local/bin/claude',
    });
    expect(claude.runs.filter((r) => r.program !== 'pwd').map((r) => r.program)).toEqual(
      expect.arrayContaining(['/usr/local/bin/claude']),
    );
  });

  it("points the turn's Claude process at mcp-server with III_MCP_URL, and III_CLI for the hooks", async () => {
    // The worker's own III_CLI, so the test does not depend on an `iii` on
    // the PATH of the machine running it.
    vi.stubEnv('III_CLI', '/opt/iii/bin/iii');
    try {
      const { capture } = await runTurn(
        { prompt: 'x', session_id: 's1', cwd: '/repo/a' },
        fullTurn,
        {},
        true,
      );
      expect(capture.options?.settings).toBeUndefined();
      const env = capture.options?.env as Record<string, string>;
      expect(env.III_MCP_URL).toBe('http://127.0.0.1:3111/mcp');
      expect(env.III_PLUGIN_MCP_URL).toBe('http://127.0.0.1:3111/mcp');
      expect(env.III_CLI).toBe('/opt/iii/bin/iii');
      // The worker's own environment still reaches the CLI.
      expect(env.PATH).toBe(process.env.PATH);
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it('leaves III_CLI out when the worker has no iii CLI, and still sets III_MCP_URL', async () => {
    vi.stubEnv('III_CLI', '');
    vi.stubEnv('PATH', '/nonexistent-iii-test-path');
    try {
      const { capture } = await runTurn(
        { prompt: 'x', session_id: 's1-nocli', cwd: '/repo/a' },
        fullTurn,
        {},
        true,
      );
      const env = capture.options?.env as Record<string, string>;
      expect(env.III_MCP_URL).toBe('http://127.0.0.1:3111/mcp');
      expect('III_CLI' in env && env.III_CLI !== '').toBe(false);
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it('reads the http address fresh for every turn', async () => {
    const fake = fakeIii();
    let port = 3111;
    const realCall = fake.iii.call.bind(fake.iii);
    (fake.iii as { call: unknown }).call = async (req: { function_id: string }) => {
      if (req.function_id === 'http::status') return { url: `http://127.0.0.1:${port}` };
      return realCall(req as never);
    };
    const cfg = await baseConfig();
    const emit = (await observedFeeds(fake)).agent.emit;
    const envs: Record<string, string>[] = [];
    for (const next of [3111, 4111]) {
      port = next;
      const capture: QueryCapture = { interrupted: false };
      queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
      await executeRun(
        fake.iii,
        cfg,
        emit,
        emit,
        RunPayloadSchema.parse({ prompt: 'x', session_id: `p${next}` }),
      );
      envs.push(capture.options?.env as Record<string, string>);
    }
    expect(envs.map((e) => e.III_MCP_URL)).toEqual([
      'http://127.0.0.1:3111/mcp',
      'http://127.0.0.1:4111/mcp',
    ]);
  });

  it('runs the turn without the plugin when it cannot be installed, reading no settings', async () => {
    const claude = fakeClaude();
    claude.fail.add('plugin install');
    vi.mocked(localRun).mockImplementation(claude.run);
    const { capture, result } = await runTurn({ prompt: 'x', session_id: 's1', cwd: '/repo/a' });
    expect(result).toMatchObject({ is_error: false });
    expect(capture.options?.settingSources).toEqual([]);
    expect(capture.options?.settings).toBeUndefined();
  });

  it("never replaces Claude Code's system prompt with an agent", async () => {
    const { capture } = await runTurn({ prompt: 'x', session_id: 's1' }, fullTurn, {}, true);
    expect(capture.options?.agent).toBeUndefined();
    const sp = capture.options?.systemPrompt as { type: string; preset?: string; append?: string };
    expect(sp).toMatchObject({ type: 'preset', preset: 'claude_code' });
  });

  it('with mcp-server on the engine, appends default-mcp and allows the iii tools', async () => {
    const { capture } = await runTurn({ prompt: 'x', session_id: 's1' }, fullTurn, {}, true);
    const sp = capture.options?.systemPrompt as { append?: string };
    // default-mcp, not the CLI-only runtime text: that one says to act only
    // through the `iii` CLI, which contradicts default-mcp's iii_call.
    expect(sp.append).not.toContain('# iii runtime');
    expect(sp.append).toContain('You are an iii agent. Call the engine with iii_call.');
    const allowed = capture.options?.allowedTools as string[];
    for (const t of ['iii_call', 'iii_observe', 'iii_observations_poll', 'iii_status'])
      expect(allowed).toContain(`mcp__plugin_iii_iii__${t}`);
    expect(allowed).not.toContain('mcp__plugin_iii_iii__iii_secret_store');
  });

  it('with mcp-server, stacks default-mcp with a user append and no runtime text', async () => {
    const { capture } = await runTurn(
      { prompt: 'x', session_id: 's1', append_system_prompt: 'house rules' },
      fullTurn,
      {},
      true,
    );
    const sp = capture.options?.systemPrompt as { append?: string };
    expect(sp.append).toBe('You are an iii agent. Call the engine with iii_call.\n\nhouse rules');
  });

  it('with the approval gate on, iii_call and iii_observe go through the gate', async () => {
    const { capture } = await runTurn(
      { prompt: 'x', session_id: 's1' },
      fullTurn,
      { approval_gate: true },
      true,
    );
    const allowed = capture.options?.allowedTools as string[];
    expect(allowed).not.toContain('mcp__plugin_iii_iii__iii_call');
    expect(allowed).not.toContain('mcp__plugin_iii_iii__iii_observe');
    expect(allowed).toContain('mcp__plugin_iii_iii__iii_status');
  });

  it('without mcp-server, the turn works through the iii CLI as before', async () => {
    const { capture } = await runTurn({ prompt: 'x', session_id: 's1' });
    const sp = capture.options?.systemPrompt as { append?: string };
    expect(sp.append).toContain('# iii runtime');
    expect(sp.append).not.toContain('iii_call');
    const allowed = capture.options?.allowedTools as string[];
    expect(allowed).toContain('Bash(iii *)');
    expect(allowed.filter((t) => t.startsWith('mcp__plugin_iii_iii__'))).toEqual([]);
  });

  it('does not touch the plugin when the iii context is off', async () => {
    const { capture } = await runTurn({ prompt: 'x', session_id: 's1', iii_context: false });
    expect(vi.mocked(localRun)).not.toHaveBeenCalled();
    expect(capture.options?.plugins).toBeUndefined();
    expect(capture.options?.settingSources).toEqual([]);
    expect(capture.options?.agent).toBeUndefined();
  });

  it("lets a caller's own options.agent through", async () => {
    const { capture } = await runTurn({
      prompt: 'x',
      session_id: 's1',
      options: { agent: 'reviewer' },
    });
    expect(capture.options?.agent).toBe('reviewer');
  });

  it('a caller-supplied system_prompt wins verbatim with nothing appended', async () => {
    const { capture } = await runTurn({ prompt: 'x', session_id: 's1', system_prompt: 'override' });
    expect(capture.options?.systemPrompt).toBe('override');
  });

  it('passes worker defaults and named fields to query options', async () => {
    const { capture } = await runTurn({
      prompt: 'x',
      session_id: 's1',
      cwd: '/repo',
      model: 'claude-sonnet-4-6',
      permission_mode: 'plan',
      max_turns: 7,
    });
    expect(capture.prompt).toBe('x');
    expect(capture.options).toMatchObject({
      cwd: '/repo',
      model: 'claude-sonnet-4-6',
      permissionMode: 'plan',
      maxTurns: 7,
      settingSources: ['local'],
    });
  });

  it('forwards raw SDK options verbatim and lets them win over derived fields', async () => {
    const { capture } = await runTurn({
      prompt: 'x',
      session_id: 's1',
      max_turns: 7,
      options: { forkSession: true, includePartialMessages: true, maxTurns: 3 },
    });
    expect(capture.options).toMatchObject({
      forkSession: true,
      includePartialMessages: true,
      maxTurns: 3,
    });
  });

  it('resumes the prior Claude session for a known session_id', async () => {
    const fake = fakeIii();
    fake.state.set('claude_sessions/s1', {
      session_id: 's1',
      claude_session_id: 'cs-prior',
      cwd: '/repo',
      model: '',
      status: 'done',
      turns: 1,
      total_cost_usd: 0.01,
      usage: null,
      updated_at_ms: 1,
    });
    const cfg = await baseConfig();
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
    const emit = (await observedFeeds(fake)).agent.emit;
    const result = await executeRun(
      fake.iii,
      cfg,
      emit,
      emit,
      RunPayloadSchema.parse({ prompt: 'again', session_id: 's1' }),
    );
    expect(capture.options?.resume).toBe('cs-prior');
    expect(result.num_turns).toBe(3);
  });

  it('honors per-turn cwd and model overrides on a resumed session', async () => {
    const fake = fakeIii();
    fake.state.set('claude_sessions/s1', {
      session_id: 's1',
      claude_session_id: 'cs-prior',
      cwd: '/old/repo',
      model: 'old-model',
      status: 'done',
      turns: 1,
      total_cost_usd: 0,
      usage: null,
      updated_at_ms: 1,
    });
    const cfg = await baseConfig();
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
    const emit = (await observedFeeds(fake)).agent.emit;
    await executeRun(
      fake.iii,
      cfg,
      emit,
      emit,
      RunPayloadSchema.parse({
        prompt: 'x',
        session_id: 's1',
        cwd: '/new/repo',
        model: 'new-model',
      }),
    );
    expect(capture.options).toMatchObject({
      cwd: '/new/repo',
      model: 'new-model',
      resume: 'cs-prior',
    });
  });

  it('extracts the prompt from the last user message of a messages payload', async () => {
    const { capture } = await runTurn({
      session_id: 's1',
      messages: [
        { role: 'user', content: [{ type: 'text', text: 'first' }] },
        { role: 'assistant', content: [{ type: 'text', text: 'reply' }] },
        { role: 'user', content: [{ type: 'text', text: 'second' }] },
      ],
    });
    expect(capture.prompt).toBe('second');
  });

  it('marks the record error and still closes the turn when the SDK throws', async () => {
    const fake = fakeIii();
    const cfg = await baseConfig();
    queryMock.mockImplementation((() => {
      return {
        async *[Symbol.asyncIterator]() {
          yield { type: 'system', subtype: 'init', session_id: 'cs-1' };
          throw new Error('spawn failed');
        },
        interrupt: async () => {},
      };
    }) as never);
    const emit = (await observedFeeds(fake)).agent.emit;
    const result = await executeRun(
      fake.iii,
      cfg,
      emit,
      emit,
      RunPayloadSchema.parse({ prompt: 'x', session_id: 's1' }),
    );
    expect(result.is_error).toBe(true);
    expect(result.stop_reason).toBe('error');
    expect(String(result.result)).toContain('spawn failed');
    const record = fake.state.get('claude_sessions/s1') as { status: string };
    expect(record.status).toBe('error');
    const types = fake.feedFrames(ON_AGENT_EVENT_FN).map((f) => (f.event as { type: string }).type);
    expect(types).toContain('turn_end');
    expect(types).toContain('agent_end');
  });

  it('reports non-success result subtypes as the stop reason', async () => {
    const turn = [
      { type: 'system', subtype: 'init', session_id: 'cs-1' },
      { ...fullTurn[3], subtype: 'error_max_turns', is_error: true },
    ];
    const { result } = await runTurn({ prompt: 'x', session_id: 's1' }, turn);
    expect(result.stop_reason).toBe('error_max_turns');
    expect(result.is_error).toBe(true);
  });

  it('omits the resume option for a fresh session', async () => {
    const { capture } = await runTurn({ prompt: 'x', session_id: 'fresh' });
    expect(capture.options).not.toHaveProperty('resume');
  });
});

describe('approval gate', () => {
  async function captureCanUseTool(policyReply: () => Promise<unknown>) {
    const fake = fakeIii();
    const cfg = { ...(await baseConfig()), approval_gate: true };
    const originalCall = fake.iii.call.bind(fake.iii);
    (fake.iii as { call: unknown }).call = async (req: {
      function_id: string;
      payload: Record<string, unknown>;
    }) => {
      if (req.function_id === 'policy::check_permissions') return policyReply();
      return originalCall(req as never);
    };
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
    const emit = (await observedFeeds(fake)).agent.emit;
    await executeRun(
      fake.iii,
      cfg,
      emit,
      emit,
      RunPayloadSchema.parse({ prompt: 'x', session_id: 's1' }),
    );
    return capture.options?.canUseTool as (
      tool: string,
      input: Record<string, unknown>,
    ) => Promise<{ behavior: string; message?: string }>;
  }

  it('allows when the policy says allow', async () => {
    const canUseTool = await captureCanUseTool(async () => ({ decision: 'allow' }));
    expect(canUseTool).toBeTypeOf('function');
    await expect(canUseTool('Bash', { command: 'ls' })).resolves.toMatchObject({
      behavior: 'allow',
    });
  });

  it('denies when the policy says deny', async () => {
    const canUseTool = await captureCanUseTool(async () => ({ decision: 'deny' }));
    await expect(canUseTool('Bash', { command: 'rm' })).resolves.toMatchObject({
      behavior: 'deny',
    });
  });

  it('fails closed when the policy is unreachable', async () => {
    const canUseTool = await captureCanUseTool(async () => {
      throw new Error('gate down');
    });
    const verdict = await canUseTool('Bash', { command: 'ls' });
    expect(verdict.behavior).toBe('deny');
    expect(verdict.message).toContain('fail-closed');
  });

  it('does not install canUseTool when the gate is off', async () => {
    const { capture } = await runTurn({ prompt: 'x', session_id: 's1' });
    expect(capture.options).not.toHaveProperty('canUseTool');
  });

  it('caller options cannot shadow the gate', async () => {
    const fake = fakeIii();
    const cfg = { ...(await baseConfig()), approval_gate: true };
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
    const emit = (await observedFeeds(fake)).agent.emit;
    await executeRun(
      fake.iii,
      cfg,
      emit,
      emit,
      RunPayloadSchema.parse({
        prompt: 'x',
        session_id: 's1',
        options: { canUseTool: 'overridden', permissionMode: 'bypassPermissions' },
      }),
    );
    expect(capture.options?.canUseTool).toBeTypeOf('function');
    expect(capture.options?.permissionMode).not.toBe('bypassPermissions');
  });

  it('the named permission_mode field cannot bypass the gate either', async () => {
    const fake = fakeIii();
    const cfg = { ...(await baseConfig()), approval_gate: true };
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
    const emit = (await observedFeeds(fake)).agent.emit;
    await executeRun(
      fake.iii,
      cfg,
      emit,
      emit,
      RunPayloadSchema.parse({
        prompt: 'x',
        session_id: 's1',
        permission_mode: 'bypassPermissions',
      }),
    );
    expect(capture.options?.permissionMode).toBe('default');
    expect(capture.options?.canUseTool).toBeTypeOf('function');
  });
});

describe('bridged turn options', () => {
  it('host bridge sentinel: the spawn hook and a suffix-free path a caller cannot replace', async () => {
    const { capture } = await runTurn(
      {
        prompt: 'x',
        session_id: 's1',
        options: { pathToClaudeCodeExecutable: '/caller/bin/claude.js' },
      },
      fullTurn,
      { host_bridge: true },
    );
    expect(capture.options?.spawnClaudeCodeProcess).toBeTypeOf('function');
    const path = capture.options?.pathToClaudeCodeExecutable as string;
    expect(path).toBe('claude-host-bridge');
    expect(path).not.toMatch(/\.[A-Za-z]+$/);
  });

  it('host bridge off: no spawn hook, and the caller keeps its own path', async () => {
    const { capture } = await runTurn({
      prompt: 'x',
      session_id: 's1',
      options: { pathToClaudeCodeExecutable: '/caller/bin/claude.js' },
    });
    expect(capture.options).not.toHaveProperty('spawnClaudeCodeProcess');
    expect(capture.options?.pathToClaudeCodeExecutable).toBe('/caller/bin/claude.js');
  });
});

describe('bridged turn on the prepared host', () => {
  const NO_CLAUDE = 'claude is not on the terminal host and auto_install is off';

  /** A session whose last turn ended, as the record a later turn loads. */
  function priorSession(fake: FakeIii, over: Record<string, unknown> = {}) {
    fake.state.set('claude_sessions/s1', {
      session_id: 's1',
      claude_session_id: 'cs-prior',
      cwd: '',
      model: '',
      status: 'done',
      turns: 1,
      total_cost_usd: 0,
      usage: null,
      updated_at_ms: 1,
      ...over,
    });
  }

  async function bridgedTurn(
    setup: {
      payload?: Record<string, unknown>;
      host?: HostPrepared;
      script?: HostScript;
      prior?: Record<string, unknown>;
      bridge?: boolean;
      messages?: Array<Record<string, unknown>>;
    } = {},
  ) {
    const fake = fakeIii();
    const host = onHost(fake, setup.script);
    if (setup.prior) priorSession(fake, setup.prior);
    const cfg = { ...(await baseConfig()), host_bridge: setup.bridge ?? true };
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(setup.messages ?? fullTurn, capture) as never);
    const emit = (await observedFeeds(fake)).agent.emit;
    const outcome = executeRun(
      fake.iii,
      cfg,
      emit,
      emit,
      RunPayloadSchema.parse({ prompt: 'x', session_id: 's1', ...setup.payload }),
      undefined,
      () => setup.host ?? HOST,
    );
    return { fake, host, capture, outcome };
  }

  const savedStatuses = (fake: FakeIii) =>
    fake.calls
      .filter((c) => c.function_id === 'state::set' && c.payload.scope === 'claude_sessions')
      .map((c) => (c.payload.value as { status: string }).status);

  it('bridged turn uses host executable: no claude in the worker, the host one is spawned', async () => {
    const path = process.env.PATH;
    process.env.PATH = '';
    try {
      const turn = await bridgedTurn({ payload: { cwd: '/repo' } });
      expect(await turn.outcome).toMatchObject({ is_error: false, result: 'done' });
      const spawn = turn.capture.options?.spawnClaudeCodeProcess as (o: unknown) => unknown;
      spawn({
        command: 'claude-host-bridge',
        args: ['--output-format', 'stream-json'],
        cwd: '/repo',
        env: {},
        signal: new AbortController().signal,
      });
      await vi.waitFor(() =>
        expect(
          turn.fake.calls.find((c) => c.function_id === 'shell::exec_bg')?.payload,
        ).toMatchObject({ command: '/Users/op/.local/bin/claude', cwd: '/repo' }),
      );
      // The plugin check ran on the host too, with the same claude.
      expect(vi.mocked(localRun)).not.toHaveBeenCalled();
      expect(turn.host.claude.runs.some((r) => r.program === HOST.executable)).toBe(true);
    } finally {
      process.env.PATH = path;
    }
  });

  it("no host claude errors before working: the cached host's detail, no query", async () => {
    const turn = await bridgedTurn({
      host: { ...HOST, executable: '', detail: NO_CLAUDE },
      prior: {},
    });
    await expect(turn.outcome).rejects.toThrow(NO_CLAUDE);
    expect(queryMock).not.toHaveBeenCalled();
    expect(savedStatuses(turn.fake)).not.toContain('working');
    expect(turn.fake.state.get('claude_sessions/s1')).toMatchObject({ status: 'done' });
  });

  it('bridge pre-flight: with ide not registered the turn errors naming ide, never working', async () => {
    const fake = fakeIii();
    onHost(fake);
    fake.state.set('claude_sessions/s1', {
      session_id: 's1',
      claude_session_id: null,
      cwd: '',
      model: '',
      status: 'done',
      turns: 1,
      total_cost_usd: 0,
      usage: null,
      updated_at_ms: 1,
    });
    const withIde = fake.iii.call.bind(fake.iii);
    const asked: unknown[] = [];
    (fake.iii as { call: unknown }).call = async (req: {
      function_id: string;
      payload: Record<string, unknown>;
    }) => {
      if (req.function_id === 'engine::functions::info') {
        asked.push(req.payload);
        throw new Error("Function 'shell::exec_bg' is not registered.");
      }
      return withIde(req as never);
    };
    const cfg = { ...(await baseConfig()), host_bridge: true };
    const emit = (await observedFeeds(fake)).agent.emit;
    await expect(
      executeRun(
        fake.iii,
        cfg,
        emit,
        emit,
        RunPayloadSchema.parse({ prompt: 'x', session_id: 's1' }),
        undefined,
        () => HOST,
      ),
    ).rejects.toThrow(/the ide worker is not running/);
    expect(asked).toEqual([{ function_id: 'shell::exec_bg' }]);
    expect(queryMock).not.toHaveBeenCalled();
    expect(savedStatuses(fake)).not.toContain('working');
    expect(fake.state.get('claude_sessions/s1')).toMatchObject({ status: 'done' });
  });

  it('bridged cwd missing: the turn ends with an error naming the folder', async () => {
    const turn = await bridgedTurn({
      payload: { cwd: '/not/on/host' },
      script: { missing: ['/not/on/host'] },
    });
    await expect(turn.outcome).rejects.toThrow('/not/on/host');
    expect(queryMock).not.toHaveBeenCalled();
    expect(turn.host.execs[0]).toMatchObject({ command: 'pwd', args: ['-P'], cwd: '/not/on/host' });
  });

  it('cwd error leaves status: claude::status never shows working', async () => {
    const fake = fakeIii();
    onHost(fake, { missing: ['/not/on/host'] });
    const cfg = { ...(await baseConfig()), host_bridge: true };
    const feeds = registerAgentFeeds(fake.iii);
    register(
      fake.iii,
      () => cfg,
      feeds.agent.emit,
      feeds.raw.emit,
      undefined,
      () => HOST,
    );
    await expect(
      fake.registered.get('claude::run')?.({ prompt: 'x', session_id: 's1', cwd: '/not/on/host' }),
    ).rejects.toThrow('/not/on/host');
    const status = (await fake.registered.get('claude::status')?.({ session_id: 's1' })) as {
      live: boolean;
      record: { status: string } | null;
    };
    expect(status.live).toBe(false);
    expect(status.record?.status).not.toBe('working');
  });

  it("bridged empty cwd: no cwd in the options or the spawn, ide's default directory", async () => {
    const turn = await bridgedTurn();
    expect(await turn.outcome).toMatchObject({ is_error: false });
    expect(turn.capture.options).not.toHaveProperty('cwd');
    const spawn = turn.capture.options?.spawnClaudeCodeProcess as (o: unknown) => unknown;
    spawn({ command: 'x', args: [], env: {}, signal: new AbortController().signal });
    await vi.waitFor(() =>
      expect(turn.fake.calls.some((c) => c.function_id === 'shell::exec_bg')).toBe(true),
    );
    const job = turn.fake.calls.find((c) => c.function_id === 'shell::exec_bg');
    expect(job?.payload).not.toHaveProperty('cwd');
    expect(turn.host.execs.every((e) => e.cwd === undefined || e.cwd === IDE_DEFAULT)).toBe(true);
  });

  it('resume of vm session errors: its transcript is not on the host, nothing migrated', async () => {
    const turn = await bridgedTurn({ prior: { claude_session_id: 'cs-vm' } });
    await expect(turn.outcome).rejects.toThrow(/cs-vm is not on the terminal host/);
    expect(queryMock).not.toHaveBeenCalled();
    expect(savedStatuses(turn.fake)).not.toContain('working');
    expect(turn.fake.state.get('claude_sessions/s1')).toMatchObject({
      claude_session_id: 'cs-vm',
      status: 'done',
    });
    // Only a lookup: nothing was written or copied on the host.
    expect(turn.host.execs.filter((e) => e.command === 'sh')).toHaveLength(1);
    expect(turn.fake.calls.some((c) => c.function_id.startsWith('shell::fs::'))).toBe(false);
  });

  it('resume with host transcript goes on, whether or not its earlier turn was bridged', async () => {
    const bridged = await bridgedTurn({ prior: { claude_session_id: 'cs-host', bridged: true } });
    expect(await bridged.outcome).toMatchObject({ is_error: false });
    expect(bridged.capture.options?.resume).toBe('cs-host');

    queryMock.mockReset();
    const hostProcess = await bridgedTurn({
      prior: { claude_session_id: 'cs-host' },
      script: { transcripts: ['cs-host'] },
    });
    expect(await hostProcess.outcome).toMatchObject({ is_error: false });
    expect(hostProcess.capture.options?.resume).toBe('cs-host');
    expect(hostProcess.fake.state.get('claude_sessions/s1')).toMatchObject({ bridged: true });
  });

  it("caller resume not checked: a caller's options.resume replaces the stored id", async () => {
    const turn = await bridgedTurn({
      prior: { claude_session_id: 'cs-vm' },
      payload: { options: { resume: 'cs-caller' } },
    });
    expect(await turn.outcome).toMatchObject({ is_error: false });
    expect(turn.capture.options?.resume).toBe('cs-caller');
    expect(turn.host.execs.filter((e) => e.command === 'sh')).toHaveLength(0);
  });

  it("bridge off adds no resume check: the CLI's own error for an unknown conversation", async () => {
    const unknown = 'No conversation found with session ID: cs-host';
    const turn = await bridgedTurn({
      bridge: false,
      prior: { claude_session_id: 'cs-host', bridged: true },
      messages: [
        { ...resultMsg, subtype: 'error_during_execution', is_error: true, result: unknown },
      ],
    });
    expect(await turn.outcome).toMatchObject({ is_error: true, result: unknown });
    expect(turn.capture.options?.resume).toBe('cs-host');
    expect(turn.capture.options).not.toHaveProperty('spawnClaudeCodeProcess');
    expect(turn.host.execs).toHaveLength(0);
  });
});

describe('bridged turn under the approval gate', () => {
  type Verdict = { behavior: string; message?: string };

  /**
   * A turn whose one Bash call asks the gate first, as the Agent SDK does: the
   * tool result and the final text say what the gate let happen.
   */
  async function gatedBridgedTurn(policyReply: () => Promise<unknown>) {
    const fake = fakeIii();
    const cfg = { ...(await baseConfig()), approval_gate: true, host_bridge: true };
    onHost(fake);
    const policyCalls: Array<Record<string, unknown>> = [];
    const originalCall = fake.iii.call.bind(fake.iii);
    (fake.iii as { call: unknown }).call = async (req: Record<string, unknown>) => {
      if (req.function_id === 'policy::check_permissions') {
        policyCalls.push(req);
        return policyReply();
      }
      return originalCall(req as never);
    };
    let options: Record<string, unknown> = {};
    queryMock.mockImplementation(((args: { options: Record<string, unknown> }) => {
      options = args.options;
      const canUseTool = args.options.canUseTool as (
        tool: string,
        input: Record<string, unknown>,
      ) => Promise<Verdict>;
      return {
        async *[Symbol.asyncIterator]() {
          yield initMsg;
          yield assistantMsg;
          const verdict = await canUseTool('Bash', { command: 'ls' });
          const ran = verdict.behavior === 'allow';
          yield {
            type: 'user',
            message: {
              content: [
                {
                  type: 'tool_result',
                  tool_use_id: 'toolu_1',
                  content: ran ? 'README.md' : verdict.message,
                  is_error: !ran,
                },
              ],
            },
          };
          yield {
            ...resultMsg,
            result: ran ? 'the folder holds README.md' : 'I could not list it',
          };
        },
        interrupt: async () => {},
      };
    }) as never);
    const emit = (await observedFeeds(fake)).agent.emit;
    const result = await executeRun(
      fake.iii,
      cfg,
      emit,
      emit,
      RunPayloadSchema.parse({ prompt: 'list the folder', session_id: 's1' }),
      undefined,
      () => HOST,
    );
    return { result, options, policyCalls };
  }

  it('bridge approval allow: the tool call runs and the result holds its output', async () => {
    const { result, options, policyCalls } = await gatedBridgedTurn(async () => ({
      decision: 'allow',
    }));
    expect(options.spawnClaudeCodeProcess).toBeTypeOf('function');
    expect(policyCalls).toHaveLength(1);
    expect(policyCalls[0]).toMatchObject({
      payload: { session_id: 's1', function_id: 'claude-code::Bash', args: { command: 'ls' } },
      timeoutMs: 5_000,
    });
    expect(result).toMatchObject({
      result: 'the folder holds README.md',
      stop_reason: 'end',
      is_error: false,
    });
  });

  it('bridge approval deny: any other answer, or none in time, denies and the turn goes on', async () => {
    const replies: Array<() => Promise<unknown>> = [
      async () => ({ decision: 'deny' }),
      async () => ({ decision: 'ask' }),
      async () => ({}),
      async () => {
        throw new Error('policy::check_permissions timed out after 5000ms');
      },
    ];
    for (const reply of replies) {
      const { result, options, policyCalls } = await gatedBridgedTurn(reply);
      expect(options.spawnClaudeCodeProcess).toBeTypeOf('function');
      expect(policyCalls).toHaveLength(1);
      expect(result).toMatchObject({
        result: 'I could not list it',
        stop_reason: 'end',
        is_error: false,
      });
    }
  });
});

describe('event feed delivery during a turn', () => {
  it('a refused feed call never fails the turn', async () => {
    const fake = fakeIii();
    const cfg = await baseConfig();
    queryMock.mockImplementation(scriptedQuery(fullTurn, { interrupted: false }) as never);
    const feeds = await observedFeeds(fake);
    const real = fake.iii.call.bind(fake.iii);
    (fake.iii as { call: unknown }).call = async (req: { function_id: string }) => {
      if (req.function_id === ON_AGENT_EVENT_FN || req.function_id === ON_RAW_EVENT_FN) {
        throw new Error('OVERFLOW');
      }
      return real(req as never);
    };
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const result = await executeRun(
      fake.iii,
      cfg,
      feeds.agent.emit,
      feeds.raw.emit,
      RunPayloadSchema.parse({ prompt: 'x', session_id: 's1' }),
    );
    expect(result).toMatchObject({ session_id: 's1', result: 'done', is_error: false });
    expect(warn).toHaveBeenCalledWith(expect.stringContaining(ON_AGENT_EVENT_FN));
    expect(warn).toHaveBeenCalledWith(expect.stringContaining(ON_RAW_EVENT_FN));
    warn.mockRestore();
  });

  it('does not touch iii-stream at all', async () => {
    const { fake } = await runTurn({ prompt: 'x', session_id: 's1' });
    expect(fake.calls.some((c) => c.function_id.startsWith('stream::'))).toBe(false);
    const feedCalls = fake.calls.filter(
      (c) => c.function_id === ON_AGENT_EVENT_FN || c.function_id === ON_RAW_EVENT_FN,
    );
    expect(feedCalls.length).toBeGreaterThan(0);
    for (const call of feedCalls) {
      expect(call.action).toEqual({ type: 'void' });
    }
  });
});

describe('turn settle in claude_turns', () => {
  const settles = (fake: FakeIii) =>
    fake.calls
      .filter((c) => c.function_id === 'state::set' && c.payload.scope === 'claude_turns')
      .map((c) => c.payload.value as Record<string, unknown>);

  it('a finished turn settles completed with its turn_id, result and Claude session', async () => {
    const { fake, result } = await runTurn({ prompt: 'x', session_id: 's1', turn_id: 't-1' });
    expect(result.turn_id).toBe('t-1');
    expect(settles(fake)).toHaveLength(1);
    expect(fake.state.get('claude_turns/s1')).toMatchObject({
      id: 's1',
      source: 'run',
      status: 'completed',
      turn_id: 't-1',
      claude_session_id: 'cs-1',
      stop_reason: 'end',
      result: 'done',
    });
    // Saved when the run started, so a restart can settle the same turn.
    expect(fake.state.get('claude_sessions/s1')).toMatchObject({ turn_id: 't-1' });
  });

  it('mints a turn_id when none is given', async () => {
    const { fake, result } = await runTurn({ prompt: 'x', session_id: 's1' });
    expect(typeof result.turn_id).toBe('string');
    expect(fake.state.get('claude_turns/s1')).toMatchObject({ turn_id: result.turn_id });
  });

  it('an error result settles error with its text', async () => {
    const turn = [
      { type: 'system', subtype: 'init', session_id: 'cs-1' },
      { ...fullTurn[3], subtype: 'error_max_turns', is_error: true, result: 'too many turns' },
    ];
    const { fake } = await runTurn({ prompt: 'x', session_id: 's1' }, turn);
    expect(settles(fake)).toHaveLength(1);
    expect(fake.state.get('claude_turns/s1')).toMatchObject({
      status: 'error',
      stop_reason: 'error_max_turns',
      error: 'too many turns',
    });
  });

  it('a setup throw settles error and still rethrows', async () => {
    const fake = fakeIii();
    const cfg = await baseConfig();
    queryMock.mockImplementation(scriptedQuery(fullTurn, { interrupted: false }) as never);
    const realCall = fake.iii.call.bind(fake.iii);
    (fake.iii as { call: unknown }).call = async (req: { function_id: string }) => {
      if (req.function_id === 'state::get') throw new Error('store down');
      return realCall(req as never);
    };
    const emit = (await observedFeeds(fake)).agent.emit;
    await expect(
      executeRun(
        fake.iii,
        cfg,
        emit,
        emit,
        RunPayloadSchema.parse({ prompt: 'x', session_id: 's1', turn_id: 't-2' }),
      ),
    ).rejects.toThrow('store down');
    expect(settles(fake)).toHaveLength(1);
    expect(fake.state.get('claude_turns/s1')).toMatchObject({
      id: 's1',
      source: 'run',
      status: 'error',
      turn_id: 't-2',
      error: 'Error: store down',
    });
  });

  it('rejects an empty or oversized turn_id', () => {
    expect(() => RunPayloadSchema.parse({ prompt: 'x', turn_id: '' })).toThrow();
    expect(() => RunPayloadSchema.parse({ prompt: 'x', turn_id: 'x'.repeat(201) })).toThrow();
  });
});

describe('bridged turn stop', () => {
  const errorResult = {
    ...resultMsg,
    subtype: 'error_during_execution',
    is_error: true,
    result: '',
    errors: ['the model call failed'],
  };

  /**
   * A live bridged turn, driven like the Agent SDK drives one: after its
   * result the process's input is closed, so an interrupt is never answered,
   * and the process runs on until `close()` ends it.
   */
  async function liveBridgedTurn(script: {
    result?: Record<string, unknown>;
    closeThrows?: boolean;
  }) {
    const fake = fakeIii();
    const cfg = { ...(await baseConfig()), host_bridge: true };
    onHost(fake);
    const feeds = registerAgentFeeds(fake.iii);
    register(
      fake.iii,
      () => cfg,
      feeds.agent.emit,
      feeds.raw.emit,
      undefined,
      () => HOST,
    );
    const seen = { interrupts: 0, closes: 0, bridged: false };
    let toolCallLive: () => void = () => {};
    const duringToolCall = new Promise<void>((resolve) => {
      toolCallLive = resolve;
    });
    let resultTaken: () => void = () => {};
    const afterResult = new Promise<void>((resolve) => {
      resultTaken = resolve;
    });
    let interrupted: () => void = () => {};
    const interruptSent = new Promise<void>((resolve) => {
      interrupted = resolve;
    });
    let closed: () => void = () => {};
    const processEnded = new Promise<void>((resolve) => {
      closed = resolve;
    });
    let inputOpen = true;
    queryMock.mockImplementation(((args: { options: Record<string, unknown> }) => {
      seen.bridged = typeof args.options.spawnClaudeCodeProcess === 'function';
      return {
        async *[Symbol.asyncIterator]() {
          yield initMsg;
          yield assistantMsg;
          if (script.result) {
            yield toolResultMsg;
            inputOpen = false;
            yield script.result;
            resultTaken();
            await processEnded;
            if (script.closeThrows) throw new Error('Claude Code process terminated by signal');
            return;
          }
          toolCallLive();
          await interruptSent;
          yield { ...errorResult, errors: ['[Request interrupted by user for tool use]'] };
        },
        interrupt: () => {
          seen.interrupts += 1;
          if (!inputOpen) return new Promise<void>(() => {});
          interrupted();
          return Promise.resolve();
        },
        close: () => {
          seen.closes += 1;
          closed();
        },
      };
    }) as never);
    const run = fake.registered.get('claude::run')?.({
      prompt: 'Run the shell command: sleep 120',
      session_id: 'bridge-stop',
    }) as Promise<Record<string, unknown>>;
    const stop = () =>
      Promise.race([
        fake.registered.get('claude::stop')?.({ session_id: 'bridge-stop' }),
        new Promise((resolve) => setTimeout(() => resolve('claude::stop never answered'), 1_000)),
      ]);
    return { fake, seen, run, stop, duringToolCall, afterResult };
  }

  it('bridge stop during a tool call: the turn ends as interrupted', async () => {
    const turn = await liveBridgedTurn({});
    await turn.duringToolCall;
    expect(await turn.stop()).toEqual({ session_id: 'bridge-stop', stopped: true });
    expect(await turn.run).toMatchObject({
      stop_reason: 'interrupted',
      is_error: false,
      result: 'Stopped by claude::stop.',
    });
    expect(turn.seen).toEqual({ interrupts: 1, closes: 0, bridged: true });
    expect(turn.fake.state.get('claude_turns/bridge-stop')).toMatchObject({ status: 'stopped' });
  });

  it('bridge stop after the result: ends the process a background command keeps alive', async () => {
    for (const closeThrows of [false, true]) {
      const turn = await liveBridgedTurn({ result: resultMsg, closeThrows });
      await turn.afterResult;
      expect(await turn.stop()).toEqual({ session_id: 'bridge-stop', stopped: true });
      expect(await turn.run).toMatchObject({
        stop_reason: 'interrupted',
        is_error: false,
        result: 'done',
      });
      expect(turn.seen).toEqual({ interrupts: 0, closes: 1, bridged: true });
      expect(turn.fake.state.get('claude_turns/bridge-stop')).toMatchObject({ status: 'stopped' });
    }
  });

  it('bridge stop after a failed result: the turn keeps its failure', async () => {
    const turn = await liveBridgedTurn({ result: errorResult });
    await turn.afterResult;
    expect(await turn.stop()).toEqual({ session_id: 'bridge-stop', stopped: true });
    expect(await turn.run).toMatchObject({
      stop_reason: 'error_during_execution',
      is_error: true,
      result: 'the model call failed',
    });
    expect(turn.seen).toEqual({ interrupts: 0, closes: 1, bridged: true });
  });
});
