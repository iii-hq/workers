import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import {
  createSchedule,
  listAllSchedules,
  releaseScheduleCalls,
  scheduleSessionAllow,
  sendToSession,
  waitForSchedule,
} from './api'

type Handler = (payload: Record<string, unknown>) => unknown

/** A host whose `iii.call` answers from `handlers`; a missing one throws the
    engine's "Function not found", as a stack without that worker does. */
function fakeHost(handlers: Record<string, Handler>) {
  const call = vi.fn(async (functionId: string, payload: Record<string, unknown> = {}) => {
    const handler = handlers[functionId]
    if (!handler) throw new Error(`${functionId}: Function not found`)
    return handler(payload)
  })
  return { host: { iii: { call } } as unknown as Host, call }
}

const tick = (id: string, extra: Record<string, unknown> = {}) => ({
  observer_id: id,
  function_id: 'cron::on-tick',
  args: { expression: '0 0 * * * *' },
  label: id,
  fires: 0,
  created_at: 1,
  ...extra,
})

describe('createSchedule', () => {
  it("lets the schedule session observe cron::on-tick, and call a call delivery's target", async () => {
    // Without these the harness refuses the agent's harness::observe: "observing
    // `cron::on-tick` is not permitted by this session's dispatch policy".
    expect(scheduleSessionAllow()).toEqual(['harness::observe', 'harness::unobserve', 'cron::on-tick'])
    expect(scheduleSessionAllow('state::get')).toContain('state::get')

    const { host, call } = fakeHost({ 'harness::send': () => ({ session_id: 's1', turn_id: 't1' }) })
    const sent = await createSchedule(host, { title: 't', instruction: 'i', model: 'm', target: 'state::get' })
    expect(sent).toEqual({ sessionId: 's1', turnId: 't1' })
    const payload = call.mock.calls[0][1] as { options: { functions: { allow: string[] } } }
    expect(payload.options.functions.allow).toEqual([
      'harness::observe',
      'harness::unobserve',
      'cron::on-tick',
      'state::get',
    ])
  })
})

describe('sendToSession', () => {
  it.each([
    [{}, 't1'],
    [{ merged: true }, undefined],
    [{ queued: true }, undefined],
    [{ deduplicated: true }, undefined],
  ])('names the turn it started, not one it joined: %j', async (how, turnId) => {
    const { host } = fakeHost({ 'harness::send': () => ({ session_id: 's1', turn_id: 't1', ...how }) })
    expect(await sendToSession(host, 's1', 'later, please')).toEqual({ sessionId: 's1', turnId })
  })
})

describe('releaseScheduleCalls', () => {
  const sleep = async () => {}
  const sent = { sessionId: 's1', turnId: 't1' }
  const held = (id: string, function_id: string, args?: Record<string, unknown>, turn_id = 't1') => ({
    function_call_id: id,
    turn_id,
    function_id,
    arguments_excerpt: args,
    pending_at: 7,
  })
  const registered =
    (...ids: string[]) =>
    () => ({ functions: ids.map((function_id) => ({ function_id })) })
  /** One turn: the gate holds `calls` until each is released, then it ends.
      `statuses` are what the chat says first. */
  function gate(calls: ReturnType<typeof held>[], statuses: string[] = []) {
    const waiting = [...calls]
    return fakeHost({
      'engine::functions::list': registered('approval::approve-always', 'approval::list-pending', 'approval::resolve'),
      'approval::approve-always': () => ({}),
      'approval::list-pending': () => ({ pending: [...waiting] }),
      'approval::resolve': ({ function_call_id }) => {
        const at = waiting.findIndex((row) => row.function_call_id === function_call_id)
        waiting.splice(at, 1)
        return { resolved: true }
      },
      'session::get': () => ({ meta: { status: statuses.shift() ?? (waiting.length > 0 ? 'working' : 'done') } }),
    })
  }
  const answers = (call: ReturnType<typeof fakeHost>['call']) =>
    call.mock.calls.filter(([id]) => id === 'approval::resolve').map(([, payload]) => payload)
  const released = (call: ReturnType<typeof fakeHost>['call']) =>
    answers(call).map((payload) => payload?.function_call_id)

  it('calls nothing of the approval gate when no worker provides it', async () => {
    const { host, call } = fakeHost({ 'engine::functions::list': registered('state::get') })
    await releaseScheduleCalls(host, sent, {}, { sleep })
    expect(call.mock.calls.map(([id]) => id)).toEqual(['engine::functions::list'])
  })

  it('releases the call that makes the schedule, and grants nothing for good', async () => {
    const { host, call } = gate([held('c1', 'harness::observe', { function_id: 'cron::on-tick' })], ['idle', 'working'])
    await releaseScheduleCalls(host, sent, {}, { sleep })
    expect(answers(call)).toEqual([{ session_id: 's1', function_call_id: 'c1', decision: 'allow', pending_at: 7 }])
    expect(call.mock.calls.filter(([id]) => id === 'approval::approve-always')).toEqual([])
  })

  it('answers an older gate, which lists no pending_at', async () => {
    const { pending_at: _, ...older } = held('c1', 'harness::observe', { function_id: 'cron::on-tick' })
    const { host, call } = gate([older as ReturnType<typeof held>])
    await releaseScheduleCalls(host, sent, {}, { sleep })
    expect(answers(call)).toEqual([{ session_id: 's1', function_call_id: 'c1', decision: 'allow' }])
  })

  it('leaves every call the person did not ask for to the person', async () => {
    const { host, call } = gate([
      held('source', 'harness::observe', { function_id: 'session::on-message-added' }),
      held('target', 'harness::observe', { function_id: 'cron::on-tick', target: { function_id: 'shell::exec' } }),
      held('other', 'harness::unobserve', { id: 'sub_other' }),
      held('call', 'shell::exec', {}),
      held('unread', 'harness::observe'),
    ])
    await releaseScheduleCalls(host, sent, { replaces: 'sub_1' }, { sleep, timeoutMs: 5_000 })
    expect(released(call)).toEqual([])
  })

  it('leaves the same call to the person when another turn makes it', async () => {
    const { host, call } = gate([
      held('before', 'harness::observe', { function_id: 'cron::on-tick' }, 't0'),
      held('after', 'harness::unobserve', { id: 'sub_1' }, 't2'),
    ])
    const asked = { replaces: 'sub_1' }
    await releaseScheduleCalls(host, sent, asked, { sleep, timeoutMs: 5_000 })
    // Nor any when the message joined a turn that was running.
    await releaseScheduleCalls(host, { sessionId: 's1' }, asked, { sleep, timeoutMs: 5_000 })
    expect(released(call)).toEqual([])
  })

  it('releases the asked target, and the observer that is replaced', async () => {
    const target = { function_id: 'state::set' }
    const { host, call } = gate([
      held('new', 'harness::observe', { function_id: 'cron::on-tick', target }),
      held('old', 'harness::unobserve', { id: 'sub_1' }),
    ])
    await releaseScheduleCalls(host, sent, { target: 'state::set', replaces: 'sub_1' }, { sleep })
    expect(released(call)).toEqual(['new', 'old'])
  })

  it('waits for the turn in a chat whose last one is done', async () => {
    const { host, call } = gate([held('c1', 'harness::observe', { function_id: 'cron::on-tick' })], ['done'])
    const answer = host.iii.call
    let reads = 0
    host.iii.call = (async (id: string, payload?: Record<string, unknown>) =>
      id === 'approval::list-pending' && reads++ === 0 ? { pending: [] } : answer(id, payload)) as typeof answer
    await releaseScheduleCalls(host, sent, {}, { sleep })
    expect(released(call)).toEqual(['c1'])
  })

  it('stops where the gate does not take its word', async () => {
    const { host, call } = fakeHost({
      'engine::functions::list': registered('approval::list-pending', 'approval::resolve'),
      'approval::list-pending': () => ({ pending: [held('c1', 'harness::observe', { function_id: 'cron::on-tick' })] }),
    })
    await releaseScheduleCalls(host, sent, {}, { sleep })
    expect(released(call)).toEqual(['c1'])
  })
})

describe('listAllSchedules', () => {
  it('finds a schedule an agent made in an ordinary chat, with that chat as its owner', async () => {
    const { host } = fakeHost({
      'session::list': (payload) =>
        payload.metadata
          ? { sessions: [{ session_id: 'page-1', title: 'Nightly' }] }
          : {
              sessions: [
                { session_id: 'page-1', title: 'Nightly' },
                { session_id: 'chat-1', title: 'Plain chat' },
                { session_id: 'chat-2', title: 'Agent chat' },
              ],
            },
      'harness::observers::list': (payload) =>
        payload.session_id === 'page-1'
          ? { observers: [tick('sub_page')] }
          : payload.session_id === 'chat-2'
            ? { observers: [tick('sub_agent', { target: 'state::get' })] }
            : { observers: [] },
      'engine::observers::list': () => ({
        observers: ['sub_page', 'sub_agent'].map((id) => ({
          id,
          function_id: 'cron::on-tick',
          target: { function_id: 'harness::observer::deliver' },
        })),
      }),
    })
    const tasks = await listAllSchedules(host)
    expect(tasks.map((task) => [task.observerId, task.sessionId, task.sessionTitle]).sort()).toEqual([
      ['sub_agent', 'chat-2', 'Agent chat'],
      ['sub_page', 'page-1', 'Nightly'],
    ])
    expect(tasks.find((task) => task.observerId === 'sub_agent')?.fromChat).toBe(true)
    expect(tasks.find((task) => task.observerId === 'sub_page')?.fromChat).toBeUndefined()
  })

  it('reads no other chat when every harness schedule is already accounted for', async () => {
    const { host, call } = fakeHost({
      'session::list': () => ({ sessions: [{ session_id: 'page-1' }] }),
      'harness::observers::list': () => ({ observers: [tick('sub_page')] }),
      'engine::observers::list': () => ({
        observers: [{ id: 'sub_page', function_id: 'cron::on-tick', target: { function_id: 'harness::observer::deliver' } }],
      }),
    })
    await listAllSchedules(host)
    expect(call.mock.calls.filter(([id]) => id === 'session::list')).toHaveLength(1)
  })
})

describe('waitForSchedule', () => {
  const sleep = async () => {}

  it('is created once the session owns a cron observer', async () => {
    let reads = 0
    const { host } = fakeHost({
      'harness::observers::list': () => ({ observers: reads++ > 1 ? [tick('sub_1')] : [] }),
      'session::get': () => ({ meta: { status: 'working' } }),
    })
    const outcome = await waitForSchedule(host, 's1', { sleep })
    expect(outcome).toMatchObject({ status: 'created', task: { observerId: 'sub_1' } })
  })

  it("fails with the agent's reply when the turn ends without one", async () => {
    const { host } = fakeHost({
      'harness::observers::list': () => ({ observers: [] }),
      'session::get': () => ({ meta: { status: 'done' } }),
      'session::messages': () => ({
        messages: [
          { message: { role: 'user', content: [{ type: 'text', text: 'Create it' }] } },
          { message: { role: 'assistant', content: [{ type: 'text', text: 'FAILED: cron::on-tick is denied by policy' }] } },
        ],
      }),
    })
    expect(await waitForSchedule(host, 's1', { sleep })).toEqual({
      status: 'failed',
      reply: 'FAILED: cron::on-tick is denied by policy',
    })
  })

  it('stays pending, never successful, while the turn has not finished', async () => {
    const { host } = fakeHost({
      'harness::observers::list': () => ({ observers: [] }),
      'session::get': () => ({ meta: { status: 'working' } }),
    })
    expect(await waitForSchedule(host, 's1', { sleep, timeoutMs: 3_000, intervalMs: 1_000 })).toEqual({
      status: 'pending',
    })
  })
})
