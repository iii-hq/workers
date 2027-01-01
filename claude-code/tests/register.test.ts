import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@anthropic-ai/claude-agent-sdk', () => ({ query: vi.fn() }));

import { query } from '@anthropic-ai/claude-agent-sdk';
import { loadConfig } from '../src/config.js';
import { ON_AGENT_EVENT_FN, ON_RAW_EVENT_FN, registerAgentFeeds } from '../src/agent-feed.js';
import { register } from '../src/run.js';
import { fakeIii, type FakeIii } from './_helpers/fake-iii.js';
import { fullTurn, scriptedQuery, type QueryCapture } from './_helpers/fake-query.js';

const queryMock = vi.mocked(query);

async function registeredWorker(
  heldElsewhere?: (claudeSessionId: string) => Promise<boolean>,
): Promise<FakeIii> {
  const fake = fakeIii();
  const cfg = await loadConfig('/nonexistent/config.yaml');
  const feeds = registerAgentFeeds(fake.iii);
  register(fake.iii, () => cfg, feeds.agent.emit, feeds.raw.emit, heldElsewhere);
  return fake;
}

beforeEach(() => {
  queryMock.mockReset();
});

describe('register', () => {
  it('registers the full claude::* surface', async () => {
    const fake = await registeredWorker();
    expect([...fake.registered.keys()].sort()).toEqual([
      'claude::on-agent-event',
      'claude::on-raw-event',
      'claude::run',
      'claude::sessions::list',
      'claude::start',
      'claude::status',
      'claude::stop',
      'claude::task',
    ]);
  });

  it('claude::run parses at the unknown boundary and runs a turn', async () => {
    const fake = await registeredWorker();
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
    const res = (await fake.registered.get('claude::run')?.({
      prompt: 'hi',
      session_id: 's1',
    })) as Record<string, unknown>;
    expect(res.result).toBe('done');
    expect(capture.prompt).toBe('hi');
  });

  it('claude::run rejects invalid payloads', async () => {
    const fake = await registeredWorker();
    await expect(
      fake.registered.get('claude::run')?.({ prompt: 'x', permission_mode: 'yolo' }),
    ).rejects.toThrow();
    await expect(fake.registered.get('claude::run')?.({ max_turns: -1 })).rejects.toThrow();
  });

  it('claude::run accepts the shared messages shape', async () => {
    const fake = await registeredWorker();
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
    const res = (await fake.registered.get('claude::run')?.({
      session_id: 's1',
      messages: [{ role: 'user', content: [{ type: 'text', text: 'go' }] }],
    })) as Record<string, unknown>;
    expect(res.result).toBe('done');
    expect(capture.prompt).toBe('go');
  });

  it('claude::start returns immediately and the turn lands in the background', async () => {
    const fake = await registeredWorker();
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
    const res = (await fake.registered.get('claude::start')?.({ prompt: 'bg' })) as Record<
      string,
      unknown
    >;
    expect(res.started).toBe(true);
    expect(typeof res.session_id).toBe('string');
    await vi.waitFor(() => {
      const record = fake.state.get(`claude_sessions/${res.session_id}`) as
        | { status: string }
        | undefined;
      expect(record?.status).toBe('done');
    });
  });

  it('claude::task delegates and nests the child session under its parent', async () => {
    // The sub-agent shape: ids at once, no result to wait for, and a child
    // session the console can nest — the same link a harness spawn writes.
    const fake = await registeredWorker();
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);

    const res = (await fake.registered.get('claude::task')?.({
      task: 'review the diff',
      parent_session_id: 'parent-1',
    })) as Record<string, unknown>;

    expect(res.started).toBe(true);
    await vi.waitFor(() => {
      const ensure = fake.calls.find((c) => c.function_id === 'session::ensure');
      expect(ensure?.payload).toMatchObject({
        session_id: res.session_id,
        title: 'review the diff',
        metadata: { parent_session_id: 'parent-1', agent: 'claude-code', spawned_by: 'agent' },
      });
    });
    await vi.waitFor(() => {
      const statuses = fake.calls
        .filter((c) => c.function_id === 'session::set-status')
        .map((c) => c.payload.status);
      expect(statuses).toEqual(['working', 'done']);
    });
    // The task text is the prompt the agent actually ran.
    expect(capture.prompt).toBe('review the diff');

    // The turn is PERSISTED, not only streamed: a window opened after the run
    // replays `session::messages`, and a sub-agent with an empty transcript
    // renders blank.
    await vi.waitFor(() => {
      const appended = fake.calls
        .filter((c) => c.function_id === 'session::append')
        .map((c) => c.payload.message as { role?: string; content?: unknown });
      expect(appended.length).toBeGreaterThanOrEqual(2);
      expect(appended[0]).toMatchObject({ role: 'user' });
      expect(JSON.stringify(appended[0].content)).toContain('review the diff');
      expect(appended.some((m) => m.role === 'assistant')).toBe(true);
    });

    // And the outcome is PUBLISHED, so an orchestrator can observe
    // `state::on-changed` for it and be notified instead of holding a call open.
    await vi.waitFor(() => {
      const outcome = fake.state.get(`agent_tasks/${res.session_id}`) as
        | Record<string, unknown>
        | undefined;
      expect(outcome).toMatchObject({
        session_id: res.session_id,
        parent_session_id: 'parent-1',
        agent: 'claude-code',
        task: 'review the diff',
        status: 'done',
      });
    });
  });

  it('claude::task publishes frames on both feeds', async () => {
    const fake = await registeredWorker();
    queryMock.mockImplementation(scriptedQuery(fullTurn, { interrupted: false }) as never);
    await fake.observeFeed(ON_AGENT_EVENT_FN, 'task-1');
    await fake.observeFeed(ON_RAW_EVENT_FN, 'task-1');

    await fake.registered.get('claude::task')?.({ task: 'review', session_id: 'task-1' });
    await vi.waitFor(() => {
      expect(fake.state.get('agent_tasks/task-1')).toMatchObject({ status: 'done' });
    });
    const agent = fake.feedFrames(ON_AGENT_EVENT_FN);
    expect(agent.map((f) => (f.event as { type: string }).type)).toEqual([
      'message_complete',
      'function_execution_start',
      'function_execution_end',
      'turn_end',
      'agent_end',
    ]);
    expect(agent.map((f) => f.seq)).toEqual([0, 1, 2, 3, 4]);
    expect(fake.feedFrames(ON_RAW_EVENT_FN).map((f) => f.event)).toEqual(fullTurn);
    // No parent and no existing child session: nothing to persist into.
    expect(fake.calls.some((c) => c.function_id === 'session::append')).toBe(false);
  });

  it('claude::task refuses a task with nothing in it', async () => {
    const fake = await registeredWorker();
    await expect(
      fake.registered.get('claude::task')?.({ parent_session_id: 'p' }),
    ).rejects.toThrow();
  });

  it('marks the session error when a background run throws mid-stream', async () => {
    const fake = await registeredWorker();
    queryMock.mockImplementation((() => ({
      async *[Symbol.asyncIterator]() {
        yield { type: 'system', subtype: 'init', session_id: 'cs-1' };
        throw new Error('stream died');
      },
      interrupt: async () => {},
    })) as never);
    const res = (await fake.registered.get('claude::start')?.({
      prompt: 'bg',
      session_id: 'bg-1',
    })) as Record<string, unknown>;
    expect(res.started).toBe(true);
    await vi.waitFor(() => {
      const record = fake.state.get('claude_sessions/bg-1') as { status: string } | undefined;
      expect(record?.status).toBe('error');
    });
  });

  it('claude::stop without a live run reports stopped: false', async () => {
    const fake = await registeredWorker();
    const res = (await fake.registered.get('claude::stop')?.({ session_id: 'ghost' })) as Record<
      string,
      unknown
    >;
    expect(res).toMatchObject({ session_id: 'ghost', stopped: false });
  });

  it('claude::stop interrupts a live run', async () => {
    const fake = await registeredWorker();
    const capture: QueryCapture = { interrupted: false };
    let release: (() => void) | undefined;
    const gate = new Promise<void>((r) => {
      release = r;
    });
    queryMock.mockImplementation(((args: { options: Record<string, unknown> }) => {
      capture.options = args.options;
      return {
        async *[Symbol.asyncIterator]() {
          yield { type: 'system', subtype: 'init', session_id: 'cs-1' };
          await gate;
        },
        interrupt: async () => {
          capture.interrupted = true;
          release?.();
        },
      };
    }) as never);

    const startRes = (await fake.registered.get('claude::start')?.({
      prompt: 'long',
      session_id: 'live-1',
    })) as Record<string, unknown>;
    await vi.waitFor(() => {
      expect(fake.state.has('claude_sessions/live-1')).toBe(true);
    });
    const stopRes = (await fake.registered.get('claude::stop')?.({
      session_id: String(startRes.session_id),
    })) as Record<string, unknown>;
    expect(stopRes.stopped).toBe(true);
    expect(capture.interrupted).toBe(true);
  });

  it('claude::stop before the query exists is honored, not lost', async () => {
    // The run's slot exists from the first moment, but the query only after
    // setup (session lookup, context, plugin). A stop in that window used to
    // report stopped: true and let the turn run anyway.
    const fake = await registeredWorker();
    queryMock.mockImplementation(scriptedQuery(fullTurn, { interrupted: false }) as never);
    let release: (() => void) | undefined;
    const held = new Promise<void>((r) => {
      release = r;
    });
    const realCall = fake.iii.call.bind(fake.iii);
    (fake.iii as { call: unknown }).call = async (req: {
      function_id: string;
      payload?: { scope?: string; key?: string };
    }) => {
      if (req.function_id === 'state::get' && req.payload?.key === 'early-1') await held;
      return realCall(req as never);
    };

    const run = fake.registered.get('claude::run')?.({ prompt: 'long', session_id: 'early-1' }) as
      | Promise<Record<string, unknown>>
      | undefined;
    const stopRes = (await fake.registered.get('claude::stop')?.({
      session_id: 'early-1',
    })) as Record<string, unknown>;
    expect(stopRes.stopped).toBe(true);
    release?.();
    const result = (await run) as Record<string, unknown>;

    expect(queryMock).not.toHaveBeenCalled();
    expect(result).toMatchObject({
      session_id: 'early-1',
      stop_reason: 'interrupted',
      is_error: false,
    });
    // The slot is free again for the next turn.
    const next = (await fake.registered.get('claude::stop')?.({ session_id: 'early-1' })) as Record<
      string,
      unknown
    >;
    expect(next.stopped).toBe(false);
  });

  it('claude::task records error, not done, when the SDK result is an error', async () => {
    // An is_error result resolves normally; the orchestrator reads agent_tasks
    // as the task's outcome, so it must say error.
    const fake = await registeredWorker();
    queryMock.mockImplementation(
      scriptedQuery(
        [
          { type: 'system', subtype: 'init', session_id: 'cs-err' },
          {
            type: 'result',
            subtype: 'error_during_execution',
            is_error: true,
            result: 'the model refused',
            num_turns: 1,
            total_cost_usd: 0,
            usage: { input_tokens: 1, output_tokens: 0 },
          },
        ],
        { interrupted: false },
      ) as never,
    );
    await fake.registered.get('claude::task')?.({ task: 'review', session_id: 'task-err' });
    await vi.waitFor(() => {
      expect(fake.state.get('agent_tasks/task-err')).toMatchObject({ status: 'error' });
    });
    expect(fake.state.get('agent_tasks/task-err')).toMatchObject({
      status: 'error',
      error: 'the model refused',
    });
  });

  it('rejects a second run while one is already live for the session', async () => {
    const fake = await registeredWorker();
    let release: (() => void) | undefined;
    const gate = new Promise<void>((r) => {
      release = r;
    });
    queryMock.mockImplementation((() => ({
      async *[Symbol.asyncIterator]() {
        yield { type: 'system', subtype: 'init', session_id: 'cs-1' };
        await gate;
      },
      interrupt: async () => release?.(),
    })) as never);

    await fake.registered.get('claude::start')?.({ prompt: 'first', session_id: 'busy-1' });
    await vi.waitFor(() => {
      expect(fake.state.has('claude_sessions/busy-1')).toBe(true);
    });
    const second = (await fake.registered.get('claude::run')?.({
      prompt: 'second',
      session_id: 'busy-1',
    })) as Record<string, unknown>;
    expect(second).toMatchObject({ session_id: 'busy-1', busy: true });
    release?.();
  });

  it('claude::status reflects the stored record and live flag', async () => {
    const fake = await registeredWorker();
    const res = (await fake.registered.get('claude::status')?.({ session_id: 'none' })) as Record<
      string,
      unknown
    >;
    expect(res).toMatchObject({ session_id: 'none', live: false, record: null });
  });

  it('claude::sessions::list returns every stored record', async () => {
    const fake = await registeredWorker();
    const capture: QueryCapture = { interrupted: false };
    queryMock.mockImplementation(scriptedQuery(fullTurn, capture) as never);
    await fake.registered.get('claude::run')?.({ prompt: 'a', session_id: 's1' });
    await fake.registered.get('claude::run')?.({ prompt: 'b', session_id: 's2' });
    const res = (await fake.registered.get('claude::sessions::list')?.({})) as {
      sessions: Array<{ session_id: string }>;
    };
    expect(res.sessions.map((s) => s.session_id).sort()).toEqual(['s1', 's2']);
  });
});

const calls: Array<[string, Record<string, unknown>]> = [
  ['claude::run', { prompt: 'x' }],
  ['claude::start', { prompt: 'x' }],
  ['claude::task', { task: 'x' }],
];

describe('options outside the list', () => {
  it.each(calls)('%s refuses one and starts nothing', async (fn, payload) => {
    const fake = await registeredWorker();
    queryMock.mockImplementation(scriptedQuery(fullTurn, { interrupted: false }) as never);
    await expect(
      fake.registered.get(fn)?.({ ...payload, session_id: 's1', options: { env: {} } }),
    ).rejects.toThrow('env');
    expect(queryMock).not.toHaveBeenCalled();
    expect(fake.state.size).toBe(0);
  });
});

describe('a conversation another process has open', () => {
  const ran = { session_id: 'h', claude_session_id: 'cs-h', cwd: '', model: '', status: 'done' };
  const invoke = async (fake: FakeIii, fn: string, payload: Record<string, unknown>) =>
    (await fake.registered.get(fn)?.({ session_id: 'h', ...payload })) as Record<string, unknown>;

  it.each(calls)('%s does not resume it', async (fn, payload) => {
    const held = vi.fn(async () => true);
    const fake = await registeredWorker(held);
    fake.state.set('claude_sessions/h', ran);
    const res = await invoke(fake, fn, payload);
    expect(res).toMatchObject({ session_id: 'h', busy: true });
    expect(res.reason).toContain('open in another process');
    if (fn !== 'claude::run') expect(res.started).toBe(false);
    expect(held).toHaveBeenCalledWith('cs-h');
    expect(queryMock).not.toHaveBeenCalled();
    // Nothing ran: no settle, no task outcome, and the slot is free.
    expect(fake.calls.some((c) => c.function_id === 'state::set')).toBe(false);
    const status = await invoke(fake, 'claude::status', {});
    expect(status.live).toBe(false);
  });

  it.each(calls)('%s runs when nothing else has it open', async (fn, payload) => {
    const fake = await registeredWorker(async () => false);
    queryMock.mockImplementation(scriptedQuery(fullTurn, { interrupted: false }) as never);
    fake.state.set('claude_sessions/h', ran);
    expect((await invoke(fake, fn, payload)).busy).toBeUndefined();
    await vi.waitFor(() => expect(fake.state.has('claude_turns/h')).toBe(true));
    expect(queryMock).toHaveBeenCalledOnce();
  });

  it('takes a turn that writes elsewhere, a first turn, and one it could not check', async () => {
    const held = vi.fn(async (id: string): Promise<boolean> => {
      if (id === 'cs-odd') throw new Error('boom');
      return true;
    });
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const fake = await registeredWorker(held);
    queryMock.mockImplementation(scriptedQuery(fullTurn, { interrupted: false }) as never);
    fake.state.set('claude_sessions/h', ran);
    fake.state.set('claude_sessions/odd', { ...ran, claude_session_id: 'cs-odd' });
    for (const payload of [
      { options: { forkSession: true } },
      { session_id: 'new' },
      { session_id: 'odd' },
    ]) {
      const res = await invoke(fake, 'claude::run', { prompt: 'x', ...payload });
      expect(res).toMatchObject({ result: 'done' });
      fake.state.set('claude_sessions/h', ran);
    }
    expect(held.mock.calls).toEqual([['cs-odd']]);
    warn.mockRestore();
  });

  it('honors a stop that arrives while it checks', async () => {
    let release: ((held: boolean) => void) | undefined;
    const fake = await registeredWorker(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );
    fake.state.set('claude_sessions/h', ran);
    const run = invoke(fake, 'claude::run', { prompt: 'x' });
    await vi.waitFor(() => expect(release).toBeDefined());
    expect(await invoke(fake, 'claude::stop', {})).toMatchObject({ stopped: true });
    release?.(false);
    expect(await run).toMatchObject({ stop_reason: 'interrupted' });
    expect(queryMock).not.toHaveBeenCalled();
  });
});

describe('turn settle through the registered functions', () => {
  const settles = (fake: FakeIii) =>
    fake.calls.filter((c) => c.function_id === 'state::set' && c.payload.scope === 'claude_turns');

  it('claude::run, claude::start and claude::task return the turn_id the settle carries', async () => {
    const fake = await registeredWorker();
    queryMock.mockImplementation(scriptedQuery(fullTurn, { interrupted: false }) as never);

    const run = (await fake.registered.get('claude::run')?.({
      prompt: 'a',
      session_id: 'r-1',
      turn_id: 't-run',
    })) as Record<string, unknown>;
    expect(run.turn_id).toBe('t-run');

    const start = (await fake.registered.get('claude::start')?.({
      prompt: 'b',
      session_id: 'st-1',
    })) as Record<string, unknown>;
    expect(start).toMatchObject({ session_id: 'st-1', started: true });
    expect(typeof start.turn_id).toBe('string');

    const task = (await fake.registered.get('claude::task')?.({
      task: 'c',
      session_id: 'tk-1',
      turn_id: 't-task',
    })) as Record<string, unknown>;
    expect(task).toMatchObject({ session_id: 'tk-1', turn_id: 't-task', started: true });

    await vi.waitFor(() => {
      expect(fake.state.get('claude_turns/st-1')).toMatchObject({
        status: 'completed',
        turn_id: start.turn_id,
      });
      expect(fake.state.get('claude_turns/tk-1')).toMatchObject({
        status: 'completed',
        turn_id: 't-task',
      });
      // The task outcome is still published as before.
      expect(fake.state.get('agent_tasks/tk-1')).toMatchObject({ status: 'done' });
    });
    expect(fake.state.get('claude_turns/r-1')).toMatchObject({ turn_id: 't-run' });
  });

  it('a stopped turn settles stopped', async () => {
    const fake = await registeredWorker();
    queryMock.mockImplementation(scriptedQuery(fullTurn, { interrupted: false }) as never);
    let release: (() => void) | undefined;
    const held = new Promise<void>((r) => {
      release = r;
    });
    const realCall = fake.iii.call.bind(fake.iii);
    (fake.iii as { call: unknown }).call = async (req: {
      function_id: string;
      payload?: { key?: string };
    }) => {
      if (req.function_id === 'state::get' && req.payload?.key === 'stop-1') await held;
      return realCall(req as never);
    };
    const run = fake.registered.get('claude::run')?.({ prompt: 'long', session_id: 'stop-1' });
    await fake.registered.get('claude::stop')?.({ session_id: 'stop-1' });
    release?.();
    await run;
    expect(fake.state.get('claude_turns/stop-1')).toMatchObject({
      status: 'stopped',
      stop_reason: 'interrupted',
    });
  });

  it('a busy call writes no settle; the run holding the slot writes one', async () => {
    const fake = await registeredWorker();
    let release: (() => void) | undefined;
    const gate = new Promise<void>((r) => {
      release = r;
    });
    queryMock.mockImplementation((() => ({
      async *[Symbol.asyncIterator]() {
        yield { type: 'system', subtype: 'init', session_id: 'cs-1' };
        await gate;
      },
      interrupt: async () => release?.(),
    })) as never);
    await fake.registered.get('claude::start')?.({ prompt: 'first', session_id: 'busy-2' });
    await vi.waitFor(() => {
      expect(fake.state.has('claude_sessions/busy-2')).toBe(true);
    });
    const second = (await fake.registered.get('claude::run')?.({
      prompt: 'second',
      session_id: 'busy-2',
    })) as Record<string, unknown>;
    expect(second.busy).toBe(true);
    expect(settles(fake)).toHaveLength(0);
    release?.();
    await vi.waitFor(() => expect(settles(fake)).toHaveLength(1));
  });

  it('lands after the slot is released and the record is final', async () => {
    // An observer that fires on the settle starts the next turn at once.
    const fake = await registeredWorker();
    queryMock.mockImplementation(scriptedQuery(fullTurn, { interrupted: false }) as never);
    const realCall = fake.iii.call.bind(fake.iii);
    let fired: { next?: unknown; status?: unknown } | undefined;
    (fake.iii as { call: unknown }).call = async (req: {
      function_id: string;
      payload: Record<string, unknown>;
    }) => {
      const out = await realCall(req as never);
      if (!fired && req.function_id === 'state::set' && req.payload.scope === 'claude_turns') {
        fired = {};
        fired.status = await fake.registered.get('claude::status')?.({ session_id: 'next-1' });
        fired.next = await fake.registered.get('claude::start')?.({
          prompt: 'follow-up',
          session_id: 'next-1',
        });
      }
      return out;
    };
    await fake.registered.get('claude::run')?.({ prompt: 'first', session_id: 'next-1' });
    expect(fired?.status).toMatchObject({ live: false, record: { status: 'done' } });
    expect(fired?.next).toMatchObject({ session_id: 'next-1', started: true });
    await vi.waitFor(() => expect(settles(fake)).toHaveLength(2));
  });
});
