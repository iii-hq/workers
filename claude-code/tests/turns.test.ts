import { randomUUID } from 'node:crypto';
import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@anthropic-ai/claude-agent-sdk', () => ({ query: vi.fn() }));

import { query } from '@anthropic-ai/claude-agent-sdk';
import { loadConfig } from '../src/config.js';
import { executeRun, RunPayloadSchema } from '../src/run.js';
import { RESTART_REASON, startupRetry } from '../src/session-link.js';
import { isHeadless, settleStaleTurns } from '../src/turns.js';
import { type FakeIii, fakeIii } from './_helpers/fake-iii.js';
import { assistantMsg, resultMsg } from './_helpers/fake-query.js';

const queryMock = vi.mocked(query);
beforeEach(() => {
  queryMock.mockReset();
});

function seed(fake: FakeIii, session_id: string, status: string, turn_id?: string) {
  fake.state.set(`claude_sessions/${session_id}`, {
    session_id,
    claude_session_id: `cs-${session_id}`,
    cwd: '',
    model: '',
    status,
    turns: 1,
    total_cost_usd: 0,
    usage: null,
    updated_at_ms: 1,
    ...(turn_id ? { turn_id } : {}),
  });
}

describe('settling turns a restart left working', () => {
  it('marks a working run error and settles its turn', async () => {
    const fake = fakeIii();
    seed(fake, 'dead-1', 'working', 't-dead');
    seed(fake, 'done-1', 'done', 't-done');
    expect(await settleStaleTurns(fake.iii, () => false)).toBe(1);
    expect(fake.state.get('claude_sessions/dead-1')).toMatchObject({ status: 'error' });
    expect(fake.state.get('claude_turns/dead-1')).toMatchObject({
      id: 'dead-1',
      source: 'boot',
      status: 'error',
      stop_reason: 'worker_restart',
      turn_id: 't-dead',
      claude_session_id: 'cs-dead-1',
      error: RESTART_REASON,
    });
    expect(fake.state.has('claude_turns/done-1')).toBe(false);
  });

  it('spares a session that ran since start', async () => {
    const fake = fakeIii();
    seed(fake, 'live-1', 'working', 't-live');
    expect(await settleStaleTurns(fake.iii, (id) => id === 'live-1')).toBe(0);
    expect(fake.state.get('claude_sessions/live-1')).toMatchObject({ status: 'working' });
    expect(fake.state.has('claude_turns/live-1')).toBe(false);
  });

  it('leaves a run that ended after the listing untouched', async () => {
    const fake = fakeIii();
    seed(fake, 'ended-1', 'working', 't-ended');
    const real = fake.iii.call.bind(fake.iii);
    (fake.iii as { call: unknown }).call = async (req: { function_id: string }) => {
      const out = await real(req as never);
      // The run saves `done` between the listing and the re-read.
      if (req.function_id === 'state::list') seed(fake, 'ended-1', 'done', 't-ended');
      return out;
    };
    expect(await settleStaleTurns(fake.iii, () => false)).toBe(0);
    expect(fake.state.get('claude_sessions/ended-1')).toMatchObject({ status: 'done' });
    expect(fake.state.has('claude_turns/ended-1')).toBe(false);
  });

  it('retries a failed listing', async () => {
    const fake = fakeIii();
    seed(fake, 'late-1', 'working', 't-late');
    const real = fake.iii.call.bind(fake.iii);
    let lists = 0;
    (fake.iii as { call: unknown }).call = async (req: { function_id: string }) => {
      if (req.function_id === 'state::list' && ++lists <= 2) throw new Error('state down');
      return real(req as never);
    };
    const saved = startupRetry.delaysMs;
    startupRetry.delaysMs = [0, 0, 0];
    try {
      expect(await settleStaleTurns(fake.iii, () => false)).toBe(1);
    } finally {
      startupRetry.delaysMs = saved;
    }
    expect(lists).toBe(3);
    expect(fake.state.get('claude_turns/late-1')).toMatchObject({ turn_id: 't-late' });
  });

  it('gives up after its bounded retries', async () => {
    const fake = fakeIii();
    (fake.iii as { call: unknown }).call = async () => {
      throw new Error('state down');
    };
    const saved = startupRetry.delaysMs;
    startupRetry.delaysMs = [0, 0];
    try {
      expect(await settleStaleTurns(fake.iii, () => false)).toBeNull();
    } finally {
      startupRetry.delaysMs = saved;
    }
  });
});

describe('the headless mark of a turn', () => {
  type Started = { options: Record<string, unknown>; marked: (id: unknown) => boolean };

  /**
   * One turn on session `s1`, optionally resuming `stored`. The query records
   * which of `watch` (and the ids in its options) were marked when it started,
   * then yields `messages`.
   */
  async function turn(
    setup: {
      stored?: string;
      options?: Record<string, unknown>;
      messages?: Array<Record<string, unknown>>;
      watch?: string[];
    } = {},
  ) {
    const fake = fakeIii();
    if (setup.stored) {
      fake.state.set('claude_sessions/s1', {
        session_id: 's1',
        claude_session_id: setup.stored,
        cwd: '',
        model: '',
        status: 'done',
        turns: 1,
        total_cost_usd: 0,
        usage: null,
        updated_at_ms: 1,
      });
    }
    const started: Started[] = [];
    queryMock.mockImplementation(((args: { options: Record<string, unknown> }) => {
      const ids = [args.options.sessionId, args.options.resume, ...(setup.watch ?? [])];
      const at = new Map(ids.map((id) => [id, typeof id === 'string' && isHeadless(id)]));
      started.push({ options: args.options, marked: (id) => at.get(id) === true });
      return {
        async *[Symbol.asyncIterator]() {
          for (const message of setup.messages ?? []) {
            if (message.type === 'throw') throw new Error('spawn refused');
            yield message;
          }
        },
        interrupt: async () => {},
      };
    }) as never);
    const emit = async () => {};
    const result = await executeRun(
      fake.iii,
      await loadConfig('/nonexistent/config.yaml'),
      emit,
      emit,
      RunPayloadSchema.parse({ prompt: 'x', session_id: 's1', options: setup.options }),
    );
    const saved = () => fake.state.get('claude_sessions/s1') as { claude_session_id: unknown };
    return { fake, result, started, saved };
  }
  const init = (id: string) => ({ type: 'system', subtype: 'init', session_id: id });
  const ended = (id: string) => [init(id), assistantMsg, { ...resultMsg, session_id: id }];

  it('marks a new session before query starts, under the generated sessionId', async () => {
    const { started, saved } = await turn({ messages: ended('placeholder') });
    expect(started).toHaveLength(1);
    const generated = started[0].options.sessionId;
    expect(generated).toMatch(/^[0-9a-f-]{36}$/);
    expect(started[0].options).not.toHaveProperty('resume');
    expect(started[0].marked(generated)).toBe(true);
    expect(saved()).toMatchObject({ claude_session_id: 'placeholder' });
  });

  it('stores the marked id while the turn runs, so the listing knows it before init', async () => {
    const { fake, started } = await turn({ messages: [] });
    const working = fake.calls
      .filter((c) => c.function_id === 'state::set' && c.payload.scope === 'claude_sessions')
      .map((c) => c.payload.value as { status: string; claude_session_id: unknown })
      .find((record) => record.status === 'working');
    expect(working?.claude_session_id).toBe(started[0].options.sessionId);
  });

  it('no init keeps the stored id: neither a new nor a forked session stores the generated id', async () => {
    const fresh = await turn({ messages: [] });
    expect(fresh.started[0].options.sessionId).toEqual(expect.any(String));
    expect(fresh.saved().claude_session_id).toBeNull();

    const stored = randomUUID();
    const forked = await turn({ stored, options: { forkSession: true }, messages: [] });
    expect(forked.started[0].options.sessionId).not.toBe(stored);
    expect(forked.saved().claude_session_id).toBe(stored);

    // A refused spawn: the query fails before any message.
    const refused = await turn({
      stored,
      options: { forkSession: true },
      messages: [{ type: 'throw' }],
    });
    expect(refused.result).toMatchObject({ is_error: true, stop_reason: 'error' });
    expect(refused.saved().claude_session_id).toBe(stored);
  });

  it('continue adds no session id: the init message marks the session', async () => {
    const id = randomUUID();
    const { started, saved } = await turn({
      options: { continue: true },
      messages: ended(id),
      watch: [id],
    });
    expect(started[0].options).not.toHaveProperty('sessionId');
    expect(started[0].options).not.toHaveProperty('resume');
    expect(started[0].marked(id)).toBe(false);
    expect(isHeadless(id)).toBe(true);
    expect(saved().claude_session_id).toBe(id);
  });

  it('marks the resumed id before query, and adds no sessionId', async () => {
    const stored = randomUUID();
    const { started } = await turn({ stored, messages: ended(stored) });
    expect(started[0].options.resume).toBe(stored);
    expect(started[0].options).not.toHaveProperty('sessionId');
    expect(started[0].marked(stored)).toBe(true);
  });

  it('marks the fork id: a generated sessionId goes with the fork', async () => {
    const stored = randomUUID();
    const { started } = await turn({
      stored,
      options: { forkSession: true },
      messages: [],
      watch: [stored],
    });
    const fork = started[0].options.sessionId;
    expect(started[0].options).toMatchObject({ resume: stored, forkSession: true });
    expect(fork).toEqual(expect.any(String));
    expect(fork).not.toBe(stored);
    expect(started[0].marked(fork)).toBe(true);
    expect(started[0].marked(stored)).toBe(false);
  });

  it('marks the caller id, not the stored one, for options.resume and options.sessionId', async () => {
    const stored = randomUUID();
    const resume = randomUUID();
    const byResume = await turn({ stored, options: { resume }, messages: [], watch: [stored] });
    expect(byResume.started[0].options.resume).toBe(resume);
    expect(byResume.started[0].options).not.toHaveProperty('sessionId');
    expect(byResume.started[0].marked(resume)).toBe(true);
    expect(byResume.started[0].marked(stored)).toBe(false);

    const other = randomUUID();
    const sessionId = randomUUID();
    const bySessionId = await turn({ options: { sessionId }, messages: [], watch: [other] });
    expect(bySessionId.started[0].options.sessionId).toBe(sessionId);
    expect(bySessionId.started[0].marked(sessionId)).toBe(true);
  });
});
