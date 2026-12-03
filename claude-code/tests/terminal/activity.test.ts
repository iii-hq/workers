import { describe, expect, it } from 'vitest';
import { ActivityTracker, callId, toolFunctionId } from '../../src/terminal/activity.js';
import type { AgentEvent } from '../../src/terminal/types.js';
import { markHeadless } from '../../src/turns.js';
import { fakeIii } from '../_helpers/fake-iii.js';

function tracker() {
  const emitted: { session: string; event: AgentEvent }[] = [];
  const emit = async (session: string, event: AgentEvent) => {
    emitted.push({ session, event });
  };
  return { emitted, tracker: new ActivityTracker(emit) };
}

describe('tool naming', () => {
  it('keeps an MCP tool with its own server and claims the rest', () => {
    expect(toolFunctionId('Write')).toBe('claude::Write');
    expect(toolFunctionId('mcp__github__create_issue')).toBe('github::create_issue');
    expect(toolFunctionId('')).toBe('claude::tool');
  });

  it('pairs a Pre with its Post even when the CLI sends no tool_use_id', () => {
    const pre = { tool_name: 'Bash', tool_input: { command: 'npm test' } };
    const post = { tool_name: 'Bash', tool_input: { command: 'npm test' } };
    expect(callId(pre)).toBe(callId(post));
    expect(callId({ tool_use_id: 'toolu_1', tool_name: 'Bash' })).toBe('toolu_1');
    expect(callId(pre)).not.toBe(callId({ tool_name: 'Bash', tool_input: { command: 'ls' } }));
  });
});

describe('a terminal turn becomes AgentEvent frames', () => {
  it('maps prompt, tool call, and stop', async () => {
    const { emitted, tracker: subject } = tracker();
    const session_id = 'session-1';

    await subject.handle({ hook_event_name: 'SessionStart', session_id });
    await subject.handle({
      hook_event_name: 'UserPromptSubmit',
      session_id,
      prompt: 'add a health endpoint',
    });
    await subject.handle({
      hook_event_name: 'PreToolUse',
      session_id,
      tool_use_id: 'toolu_1',
      tool_name: 'Write',
      tool_input: { file_path: '/ws/health.ts' },
    });
    await subject.handle({
      hook_event_name: 'PostToolUse',
      session_id,
      tool_use_id: 'toolu_1',
      tool_name: 'Write',
      tool_response: { success: true },
    });
    await subject.handle({ hook_event_name: 'Stop', session_id });

    expect(emitted.map((e) => e.event.type)).toEqual([
      'message_complete',
      'message_complete',
      'function_execution_start',
      'function_execution_end',
      'turn_end',
      'agent_end',
    ]);
    // One session, one group — and the group is READABLE: a bare UUID in a
    // trace group says nothing, so the events carry `claude-<short id>-<time>`,
    // the shape pi's extension already uses.
    const group = emitted[0].session;
    expect(group).toMatch(/^claude-[a-z0-9]{1,8}-[a-z0-9]+$/);
    expect(group).toContain(session_id.replace(/-/g, '').slice(0, 8));
    expect(emitted.every((e) => e.session === group)).toBe(true);

    const prompt = emitted[0].event;
    if (prompt.type !== 'message_complete') throw new Error('expected the prompt first');
    expect(prompt.message).toMatchObject({
      role: 'user',
      content: [{ type: 'text', text: 'add a health endpoint' }],
    });

    const start = emitted[2].event;
    if (start.type !== 'function_execution_start') throw new Error('expected a call start');
    expect(start).toMatchObject({
      function_call_id: 'toolu_1',
      function_id: 'claude::Write',
      args: { file_path: '/ws/health.ts' },
    });

    const end = emitted[3].event;
    if (end.type !== 'function_execution_end') throw new Error('expected a call end');
    expect(end.is_error).toBe(false);
    expect(end.duration_ms).toBeGreaterThanOrEqual(0);

    const turn = emitted[4].event;
    if (turn.type !== 'turn_end') throw new Error('expected turn_end');
    expect(turn.function_results).toHaveLength(1);

    const agentEnd = emitted[5].event;
    if (agentEnd.type !== 'agent_end') throw new Error('expected agent_end');
    // user prompt + assistant tool call + tool result + closing assistant
    expect(agentEnd.messages.map((m) => m.role)).toEqual([
      'user',
      'assistant',
      'function_result',
      'assistant',
    ]);
  });

  it('reads a failed tool from the response the hook carries', async () => {
    const { emitted, tracker: subject } = tracker();
    await subject.handle({
      hook_event_name: 'PreToolUse',
      session_id: 's',
      tool_use_id: 'toolu_2',
      tool_name: 'Bash',
      tool_input: { command: 'npm test' },
    });
    await subject.handle({
      hook_event_name: 'PostToolUse',
      session_id: 's',
      tool_use_id: 'toolu_2',
      tool_name: 'Bash',
      tool_response: { exit_code: 1, stderr: 'FAIL src/app.test.ts' },
    });

    const end = emitted.at(-1)?.event;
    if (end?.type !== 'function_execution_end') throw new Error('expected a call end');
    expect(end.is_error).toBe(true);
    expect(JSON.stringify(end.result.content)).toContain('FAIL src/app.test.ts');
  });

  it('reports a Post with no Pre rather than dropping it', async () => {
    const { emitted, tracker: subject } = tracker();
    await subject.handle({
      hook_event_name: 'PostToolUse',
      session_id: 's',
      tool_name: 'Read',
      tool_input: { file_path: '/ws/x.ts' },
      tool_response: 'contents',
    });
    const end = emitted.at(-1)?.event;
    if (end?.type !== 'function_execution_end') throw new Error('expected a call end');
    expect(end.function_id).toBe('claude::Read');
    expect(end.duration_ms).toBe(0);
  });

  it('answers every event, including ones it does not map', async () => {
    const { tracker: subject } = tracker();
    expect(await subject.handle({ hook_event_name: 'Notification', session_id: 's' })).toEqual({
      ok: true,
      event: 'Notification',
    });
    expect(await subject.handle({})).toEqual({ ok: true, event: 'unknown' });
  });
});

describe('a terminal turn settles in claude_turns', () => {
  const SESSION = '1c51db64-0000-4000-8000-000000000001';
  function settling() {
    const fake = fakeIii();
    const emitted: AgentEvent[] = [];
    const subject = new ActivityTracker(async (_s, event) => {
      emitted.push(event);
    }, fake.iii);
    const settles = () =>
      fake.calls.filter(
        (c) => c.function_id === 'state::set' && c.payload.scope === 'claude_turns',
      );
    return { fake, emitted, subject, settles };
  }

  it('Stop settles completed with the result, background work and turn', async () => {
    const { fake, subject } = settling();
    await subject.handle({
      hook_event_name: 'UserPromptSubmit',
      session_id: SESSION,
      prompt: 'go',
    });
    expect(subject.has(SESSION)).toBe(true);
    await subject.handle({
      hook_event_name: 'Stop',
      session_id: SESSION,
      last_assistant_message: 'all green',
      background_tasks: [{ id: 'b1' }, { id: 'b2' }],
    });
    const settle = fake.state.get(`claude_turns/${SESSION}`) as Record<string, unknown>;
    expect(settle).toMatchObject({
      id: SESSION,
      source: 'hook',
      status: 'completed',
      claude_session_id: SESSION,
      result: 'all green',
      background_tasks: 2,
    });
    expect(typeof settle.turn_id).toBe('string');
  });

  it('StopFailure closes the turn as an error and settles error', async () => {
    const { fake, emitted, subject } = settling();
    await subject.handle({
      hook_event_name: 'UserPromptSubmit',
      session_id: SESSION,
      prompt: 'go',
    });
    await subject.handle({
      hook_event_name: 'StopFailure',
      session_id: SESSION,
      error: 'rate_limit',
      error_details: '429 Too Many Requests',
    });
    expect(emitted.map((e) => e.type)).toEqual(['message_complete', 'turn_end', 'agent_end']);
    const turnEnd = emitted[1];
    if (turnEnd.type !== 'turn_end') throw new Error('expected turn_end');
    expect(turnEnd.message).toMatchObject({
      stop_reason: 'error',
      error_message: '429 Too Many Requests',
    });
    expect(fake.state.get(`claude_turns/${SESSION}`)).toMatchObject({
      status: 'error',
      error: '429 Too Many Requests',
    });
  });

  it('SessionEnd settles gone with the last turn, then forgets the session', async () => {
    const { fake, subject } = settling();
    await subject.handle({
      hook_event_name: 'UserPromptSubmit',
      session_id: SESSION,
      prompt: 'go',
    });
    await subject.handle({
      hook_event_name: 'Stop',
      session_id: SESSION,
      last_assistant_message: 'done here',
    });
    const turn = (fake.state.get(`claude_turns/${SESSION}`) as { turn_id: string }).turn_id;
    await subject.handle({ hook_event_name: 'SessionEnd', session_id: SESSION, reason: 'exit' });
    expect(fake.state.get(`claude_turns/${SESSION}`)).toMatchObject({
      status: 'gone',
      stop_reason: 'exit',
      turn_id: turn,
      result: 'done here',
    });
    expect(subject.has(SESSION)).toBe(false);
  });

  it('a non-UUID session and a headless run write nothing', async () => {
    const { settles, subject } = settling();
    await subject.handle({ hook_event_name: 'Stop' });
    await subject.handle({ hook_event_name: 'Stop', session_id: 'not-a-uuid' });
    const headless = '1c51db64-0000-4000-8000-000000000002';
    markHeadless(headless);
    await subject.handle({ hook_event_name: 'Stop', session_id: headless });
    await subject.handle({ hook_event_name: 'SessionEnd', session_id: headless });
    expect(settles()).toEqual([]);
  });
});

describe('a headless run of this worker', () => {
  it('drops a marked session whole: no feed frame, no tracker entry, no terminal turn', async () => {
    const fake = fakeIii();
    const emitted: AgentEvent[] = [];
    const subject = new ActivityTracker(async (_s, event) => {
      emitted.push(event);
    }, fake.iii);
    const marked = '1c51db64-0000-4000-8000-000000000003';
    // Marked before its init message, as a turn does before query starts.
    markHeadless(marked);
    for (const hook_event_name of [
      'SessionStart',
      'UserPromptSubmit',
      'PreToolUse',
      'PostToolUse',
      'Stop',
      'SessionEnd',
    ]) {
      expect(
        await subject.handle({
          hook_event_name,
          session_id: marked,
          prompt: 'go',
          tool_name: 'Bash',
          tool_use_id: 'toolu_9',
          last_assistant_message: 'done',
        }),
      ).toEqual({ ok: true, event: hook_event_name });
    }
    expect(emitted).toEqual([]);
    expect(subject.has(marked)).toBe(false);
    expect(fake.calls.filter((c) => c.function_id === 'state::set')).toEqual([]);

    // An unmarked session still becomes a terminal turn.
    const terminal = '1c51db64-0000-4000-8000-000000000004';
    await subject.handle({
      hook_event_name: 'UserPromptSubmit',
      session_id: terminal,
      prompt: 'go',
    });
    expect(subject.has(terminal)).toBe(true);
    expect(emitted).toHaveLength(1);
  });
});
