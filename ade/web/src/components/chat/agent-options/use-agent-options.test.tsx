// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it } from 'vitest'
import {
  AGENT_OPTIONS_HANDLER,
  type AgentOptionsClient,
  type AgentOptionsHandle,
  optionChanges,
  useAgentOptions,
} from './use-agent-options'

const GET = 'acp-codex::harness::options::get'
const SET = 'acp-codex::harness::options::set'
const ON_CHANGED = 'acp-codex::harness::options::on-changed'

/** The view on the wire, its mode set to `mode`. */
function wire(rev: number, mode = 'default', extra: object = {}) {
  return {
    rev,
    options: [
      {
        id: 'mode',
        name: 'Mode',
        type: 'select',
        permission: true,
        value: mode,
        values: [
          { value: 'default', name: 'Default' },
          { value: 'plan', name: 'Plan' },
          { value: 'auto', name: 'Auto' },
        ],
      },
    ],
    chosen: rev > 0,
    asks: rev > 0,
    auto_allow: false,
    auto_allow_level: 'chat',
    ...extra,
  }
}

type Handler = (payload: unknown) => void

/** A fake page client: records calls and observers, answers by function id. */
function fakeClient(answers: Record<string, (payload: unknown) => unknown>) {
  const handlers = new Map<string, Handler[]>()
  const calls: Array<{ fn: string; payload: unknown }> = []
  const observers: Array<{ source: unknown; target: string }> = []
  const connection: Array<(state: string) => void> = []
  const client: AgentOptionsClient = {
    browserId: 'tab',
    call: (async (fn: string, payload?: Record<string, unknown>) => {
      calls.push({ fn, payload })
      const answer = answers[fn]
      if (!answer) throw { code: 'function_not_found', message: fn }
      return answer(payload)
    }) as AgentOptionsClient['call'],
    on: ((id: string, handler: Handler) => {
      handlers.set(id, [...(handlers.get(id) ?? []), handler])
      return () =>
        handlers.set(
          id,
          (handlers.get(id) ?? []).filter((h) => h !== handler),
        )
    }) as AgentOptionsClient['on'],
    observe: ((source: unknown, target: string) => {
      const entry = { source, target }
      observers.push(entry)
      return () => observers.splice(observers.indexOf(entry), 1)
    }) as AgentOptionsClient['observe'],
    addConnectionStateListener: ((listener: (state: string) => void) => {
      connection.push(listener)
      return () => connection.splice(connection.indexOf(listener), 1)
    }) as AgentOptionsClient['addConnectionStateListener'],
  }
  /** What the engine hands the handler for a captured `on-changed` input. */
  const notice = (input: unknown) => {
    for (const handler of handlers.get(AGENT_OPTIONS_HANDLER) ?? [])
      handler({ observer_id: 'o1', status: 'ok', input })
  }
  const setConnection = (state: string) => {
    for (const listener of [...connection]) listener(state)
  }
  const called = (fn: string) =>
    calls.filter((c) => c.fn === fn).map((c) => c.payload)
  return { client, calls, observers, notice, setConnection, called }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

async function settle() {
  await act(async () => {
    for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0))
  })
}

let root: Root | null = null
let handle: AgentOptionsHandle | null = null

function Probe(props: Parameters<typeof useAgentOptions>[0]) {
  handle = useAgentOptions(props)
  return null
}

async function mount(
  client: AgentOptionsClient,
  props: {
    sessionId?: string | null
    harness?: string | null
    model?: string | null
    running?: boolean
    ready?: boolean
  } = {},
) {
  const render = (next: typeof props = {}) =>
    act(() => {
      root?.render(
        <Probe
          sessionId="s1"
          harness="acp-codex"
          running={false}
          ready
          client={client}
          {...props}
          {...next}
        />,
      )
    })
  root = createRoot(document.createElement('div'))
  await render()
  await settle()
  return render
}

const modeOf = () => handle?.view.options[0]?.value

afterEach(() => {
  act(() => root?.unmount())
  root = null
  handle = null
})

describe('useAgentOptions', () => {
  it('reads_when_the_chat_opens_the_harness_changes_and_the_connection_returns', async () => {
    let [rev, mode] = [4, 'plan']
    const fake = fakeClient({
      [GET]: () => wire(rev, mode),
      'acp-opencode::harness::options::get': () => wire(1, 'build'),
    })
    const render = await mount(fake.client)
    expect(fake.called(GET)).toEqual([{ session_id: 's1' }])
    expect(handle?.view).toMatchObject({ rev: 4, chosen: true, asks: true })
    expect(modeOf()).toBe('plan')
    expect(fake.observers).toEqual([
      {
        source: {
          function_id: ON_CHANGED,
          filters: { 'input.session_id': { $eq: 's1' } },
          capture: ['input'],
        },
        target: `${AGENT_OPTIONS_HANDLER}::tab`,
      },
    ])

    // Another agent: its own functions, and its view even with a lower rev.
    await render({ harness: 'acp-opencode' })
    await settle()
    expect(fake.calls.at(-1)).toEqual({
      fn: 'acp-opencode::harness::options::get',
      payload: { session_id: 's1' },
    })
    expect(modeOf()).toBe('build')
    expect(
      fake.observers.map(
        (o) => (o.source as { function_id: string }).function_id,
      ),
    ).toEqual(['acp-opencode::harness::options::on-changed'])

    // Back on the first, then the worker restarts: its rev starts again.
    await render({ harness: 'acp-codex' })
    await settle()
    expect(modeOf()).toBe('plan')
    ;[rev, mode] = [0, 'default']
    act(() => fake.setConnection('disconnected'))
    act(() => fake.setConnection('connected'))
    await settle()
    expect(fake.called(GET)).toHaveLength(3)
    expect(handle?.view.rev).toBe(0)
    expect(modeOf()).toBe('default')
  })

  it('a_pick_shows_at_once_and_calls_set', async () => {
    const answer = deferred<unknown>()
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answer.promise,
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    expect(modeOf()).toBe('plan')
    expect(optionChanges('s1', 'acp-codex')).toBeInstanceOf(Promise)
    await settle()
    expect(fake.called(SET)).toEqual([
      { session_id: 's1', id: 'mode', value: 'plan' },
    ])
    const pending = optionChanges('s1', 'acp-codex')
    answer.resolve(wire(3, 'plan'))
    await settle()
    await expect(pending).resolves.toBeUndefined()
    expect(optionChanges('s1', 'acp-codex')).toBeNull()
    expect(handle?.view.rev).toBe(3)
    expect(modeOf()).toBe('plan')
    expect(handle?.error).toBeNull()
  })

  it('a_refused_pick_goes_back_and_says_why', async () => {
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => {
        throw { code: 'invocation_failed', message: 'unknown value: yolo' }
      },
    })
    await mount(fake.client)
    const before = handle?.view
    act(() => handle?.pick('mode', 'yolo'))
    expect(modeOf()).toBe('yolo')
    const pending = optionChanges('s1', 'acp-codex')
    pending?.catch(() => {})
    await settle()
    await expect(pending).rejects.toMatchObject({
      message: 'unknown value: yolo',
    })
    expect(handle?.error).toBe('unknown value: yolo')
    expect(handle?.view).toEqual(before)
    expect(optionChanges('s1', 'acp-codex')).toBeNull()
    // The next pick clears what the last one said.
    act(() => handle?.pick('mode', 'plan'))
    expect(handle?.error).toBeNull()
    await settle()
  })

  it('picks_go_out_one_after_another', async () => {
    const answers = [deferred<unknown>(), deferred<unknown>()]
    let n = 0
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers[n++].promise,
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('mode', 'auto'))
    expect(modeOf()).toBe('auto')
    await settle()
    expect(fake.called(SET)).toHaveLength(1)
    answers[0].resolve(wire(3, 'plan'))
    await settle()
    expect(fake.called(SET)).toEqual([
      { session_id: 's1', id: 'mode', value: 'plan' },
      { session_id: 's1', id: 'mode', value: 'auto' },
    ])
    // A send waits for the last change out.
    expect(optionChanges('s1', 'acp-codex')).not.toBeNull()
    answers[1].resolve(wire(4, 'auto'))
    await settle()
    expect(optionChanges('s1', 'acp-codex')).toBeNull()
    expect(handle?.view.rev).toBe(4)
    expect(modeOf()).toBe('auto')
  })

  it('a_view_while_a_change_is_out_waits_for_the_last_one', async () => {
    const answers = [deferred<unknown>(), deferred<unknown>()]
    let n = 0
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers[n++].promise,
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('mode', 'auto'))
    answers[0].resolve(wire(3, 'plan'))
    await settle()
    act(() => fake.notice({ session_id: 's1', ...wire(4, 'plan') }))
    act(() => handle?.refresh())
    await settle()
    // The first answer, its notice and a read are the worker's; the pick shows.
    expect(modeOf()).toBe('auto')
    answers[1].resolve(wire(5, 'auto'))
    await settle()
    expect(handle?.view.rev).toBe(5)
    expect(modeOf()).toBe('auto')
  })

  it('a_refused_last_change_shows_the_last_view_the_worker_sent', async () => {
    const answers = [deferred<unknown>(), deferred<unknown>()]
    let n = 0
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers[n++].promise,
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('mode', 'auto'))
    answers[0].resolve(wire(3, 'plan'))
    await settle()
    act(() => fake.notice({ session_id: 's1', ...wire(4, 'plan') }))
    expect(modeOf()).toBe('auto')
    answers[1].reject({ code: 'invocation_failed', message: 'no auto here' })
    await settle()
    expect(handle?.error).toBe('no auto here')
    expect(handle?.view.rev).toBe(4)
    expect(modeOf()).toBe('plan')
  })

  it('a_send_fails_when_any_change_out_is_refused', async () => {
    const answers = [deferred<unknown>(), deferred<unknown>()]
    let n = 0
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers[n++].promise,
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('fast', true))
    const pending = optionChanges('s1', 'acp-codex')
    pending?.catch(() => {})
    answers[0].reject({ code: 'invocation_failed', message: 'plan refused' })
    await settle()
    // Said at once; the send waits for the second, still out.
    expect(handle?.error).toBe('plan refused')
    let settled = false
    pending?.catch(() => {
      settled = true
    })
    await settle()
    expect(settled).toBe(false)
    // Read after the first was refused: also fails.
    const later = optionChanges('s1', 'acp-codex')
    later?.catch(() => {})
    answers[1].resolve(wire(3))
    await settle()
    await expect(pending).rejects.toMatchObject({ message: 'plan refused' })
    await expect(later).rejects.toMatchObject({ message: 'plan refused' })
    expect(optionChanges('s1', 'acp-codex')).toBeNull()
    // It stays until the next pick of that option.
    expect(handle?.error).toBe('plan refused')
    act(() => handle?.reset())
    expect(handle?.error).toBeNull()
    await settle()
  })

  it('a_taken_change_replaces_the_earlier_refusal_of_its_option', async () => {
    const answers = [deferred<unknown>(), deferred<unknown>()]
    let n = 0
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers[n++].promise,
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('mode', 'auto'))
    const pending = optionChanges('s1', 'acp-codex')
    answers[0].reject({ code: 'invocation_failed', message: 'plan refused' })
    await settle()
    expect(handle?.error).toBe('plan refused')
    answers[1].resolve(wire(3, 'auto'))
    await settle()
    // The chat is in the mode picked last: the send goes out.
    await expect(pending).resolves.toBeUndefined()
    expect(handle?.error).toBeNull()
    expect(modeOf()).toBe('auto')
  })

  it('a_send_also_waits_for_a_change_made_while_it_waits', async () => {
    const answers = [deferred<unknown>(), deferred<unknown>()]
    let n = 0
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers[n++].promise,
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    let sent = ''
    optionChanges('s1', 'acp-codex')?.then(
      () => {
        sent = 'yes'
      },
      () => {
        sent = 'refused'
      },
    )
    act(() => handle?.pick('mode', 'auto'))
    answers[0].resolve(wire(3, 'plan'))
    await settle()
    expect(sent).toBe('')
    answers[1].reject({ code: 'invocation_failed', message: 'auto refused' })
    await settle()
    expect(sent).toBe('refused')
  })

  it('changes_of_one_chat_go_out_in_order_also_across_harnesses', async () => {
    const OTHER = 'acp-opencode::harness::options'
    const [plan, build] = [deferred<unknown>(), deferred<unknown>()]
    const codex = [plan.promise, Promise.reject(new Error('moved'))]
    codex[1].catch(() => {})
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => codex.shift(),
      [`${OTHER}::get`]: () => wire(1),
      [`${OTHER}::set`]: () => build.promise,
    })
    const render = await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('mode', 'auto'))
    let sent = false
    optionChanges('s1', 'acp-codex')?.then(() => {
      sent = true
    })
    await render({ harness: 'acp-opencode' })
    await settle()
    act(() => handle?.pick('mode', 'build'))
    await settle()
    const sets = () =>
      fake.calls
        .filter((call) => call.fn.endsWith('::set'))
        .map((call) => (call.payload as { value: string }).value)
    expect(sets()).toEqual(['plan'])
    plan.resolve(wire(3, 'plan'))
    await settle()
    expect(sets()).toEqual(['plan', 'auto', 'build'])
    // A message that waits runs in the harness the chat is in now: with its pick.
    expect(sent).toBe(false)
    build.resolve(wire(5, 'build'))
    await settle()
    expect(sent).toBe(true)
    expect(handle?.error).toBeNull()
    expect(optionChanges('s1', 'acp-codex')).toBeNull()
    expect(modeOf()).toBe('build')
  })

  it('a_queued_change_goes_out_in_order_when_the_person_leaves_the_chat_and_returns', async () => {
    const first = deferred<unknown>()
    const answers: unknown[] = [first.promise]
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers.shift() ?? wire(3),
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('mode', 'auto'))
    await settle()
    act(() => root?.unmount())
    await mount(fake.client)
    // A message sent now waits too.
    expect(optionChanges('s1', 'acp-codex')).not.toBeNull()
    act(() => handle?.pick('mode', 'default'))
    await settle()
    first.resolve(wire(3, 'plan'))
    await settle()
    expect(fake.called(SET)).toEqual(
      ['plan', 'auto', 'default'].map((value) => ({
        session_id: 's1',
        id: 'mode',
        value,
      })),
    )
  })

  it('a_change_refused_after_the_person_came_back_is_told', async () => {
    const answer = deferred<unknown>()
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answer.promise,
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => root?.unmount())
    await mount(fake.client)
    const waiting = optionChanges('s1', 'acp-codex')
    waiting?.catch(() => {})
    // A message in the harness the chat moved to is not held back by it.
    const elsewhere = optionChanges('s1', 'iii')
    answer.reject({ code: 'invocation_failed', message: 'no plan' })
    await settle()
    await expect(waiting).rejects.toMatchObject({ message: 'no plan' })
    await expect(elsewhere).resolves.toBeUndefined()
    expect(handle?.error).toBe('no plan')
  })

  it('an_old_refusal_does_not_come_back_after_a_newer_pick', async () => {
    const second = deferred<unknown>()
    const answers = [second.promise, wire(4, 'plan')]
    let refused = false
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => {
        if (refused) return answers.shift()
        refused = true
        throw { code: 'invocation_failed', message: 'no plan' }
      },
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('mode', 'auto'))
    act(() => root?.unmount())
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    second.resolve(wire(3, 'auto'))
    await settle()
    expect(optionChanges('s1', 'acp-codex')).toBeNull()
    expect(modeOf()).toBe('plan')
    expect(handle?.error).toBeNull()
  })

  it('an_old_refusal_is_told_after_a_newer_pick_of_another_option', async () => {
    const first = deferred<unknown>()
    const answers = [first.promise, wire(3)]
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers.shift(),
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => root?.unmount())
    await mount(fake.client)
    act(() => handle?.pick('fast', true))
    first.reject({ code: 'invocation_failed', message: 'no plan' })
    await settle()
    expect(modeOf()).toBe('default')
    expect(handle?.error).toBe('no plan')
  })

  it('each_refusal_of_the_changes_still_out_is_told', async () => {
    const mode = deferred<unknown>()
    const fast = deferred<unknown>()
    const answers = [mode.promise, fast.promise]
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers.shift(),
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('fast', true))
    mode.reject({ code: 'invocation_failed', message: 'no plan' })
    await settle()
    act(() => root?.unmount())
    fast.reject({ code: 'invocation_failed', message: 'no fast' })
    await mount(fake.client)
    await settle()
    expect(handle?.error).toBe('no plan no fast')
  })

  it('a_refusal_stays_when_only_the_other_refused_option_was_picked_again', async () => {
    const mode = deferred<unknown>()
    const fast = deferred<unknown>()
    const answers = [mode.promise, fast.promise, wire(3, 'auto')]
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers.shift(),
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('fast', true))
    act(() => root?.unmount())
    await mount(fake.client)
    act(() => handle?.pick('mode', 'auto'))
    mode.reject({ code: 'invocation_failed', message: 'no plan' })
    fast.reject({ code: 'invocation_failed', message: 'no fast' })
    await settle()
    expect(handle?.error).toBe('no fast')
  })

  it('a_new_refusal_is_told_beside_an_older_one_of_another_option', async () => {
    const mode = deferred<unknown>()
    const fast = deferred<unknown>()
    const again = deferred<unknown>()
    const answers = [mode.promise, fast.promise, again.promise]
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: () => answers.shift(),
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    act(() => handle?.pick('fast', true))
    act(() => root?.unmount())
    await mount(fake.client)
    act(() => handle?.pick('mode', 'auto'))
    mode.reject({ code: 'invocation_failed', message: 'no plan' })
    fast.reject({ code: 'invocation_failed', message: 'no fast' })
    again.reject({ code: 'invocation_failed', message: 'no auto' })
    await settle()
    expect(handle?.error).toBe('no auto no fast')
  })

  it('a_refusal_stays_until_its_own_option_is_changed_again', async () => {
    const fake = fakeClient({
      [GET]: () => wire(2),
      [SET]: (payload) => {
        if ((payload as { id: string }).id === 'fast') return wire(3)
        throw { code: 'invocation_failed', message: 'no plan' }
      },
    })
    await mount(fake.client)
    act(() => handle?.pick('mode', 'plan'))
    await settle()
    expect(handle?.error).toBe('no plan')
    // Another option taken says nothing of the mode that was not.
    act(() => handle?.pick('fast', true))
    await settle()
    expect(handle?.error).toBe('no plan')
    act(() => handle?.pick('mode', 'auto'))
    expect(handle?.error).toBeNull()
    await settle()
  })

  it('reads_again_when_the_agent_gets_ready_and_it_has_no_options', async () => {
    let view: object = { ...wire(0), options: [] }
    const fake = fakeClient({ [GET]: () => view })
    const render = await mount(fake.client, { ready: false })
    expect(handle).toBeNull()
    // The person signed in, and the agent was probed.
    view = wire(0)
    await render({ ready: true })
    await settle()
    expect(modeOf()).toBe('default')
    expect(fake.called(GET)).toHaveLength(2)
  })

  it('an_older_read_that_answers_late_is_dropped', async () => {
    const first = deferred<unknown>()
    const answers: unknown[] = [first.promise, wire(0)]
    const fake = fakeClient({ [GET]: () => answers.shift() })
    const render = await mount(fake.client, { ready: false })
    await render({ ready: true })
    await settle()
    expect(modeOf()).toBe('default')
    first.resolve({ ...wire(0), options: [] })
    await settle()
    expect(modeOf()).toBe('default')
  })

  it('a_pick_the_agent_no_longer_offers_any_option_for_can_be_reset', async () => {
    const fake = fakeClient({ [GET]: () => ({ ...wire(3), options: [] }) })
    await mount(fake.client)
    expect(handle?.view).toMatchObject({ options: [], chosen: true })
  })

  it('reads_again_when_a_turn_ends_and_it_has_no_options', async () => {
    let view: object = { ...wire(0), options: [] }
    const fake = fakeClient({ [GET]: () => view })
    const render = await mount(fake.client)
    expect(handle).toBeNull()
    await render({ running: true })
    expect(fake.called(GET)).toHaveLength(1)
    // The agent was installed while the turn ran.
    view = wire(1)
    await render({ running: false })
    await settle()
    expect(fake.called(GET)).toHaveLength(2)
    expect(modeOf()).toBe('default')
    // With options known, a turn's end reads nothing.
    await render({ running: true })
    await render({ running: false })
    await settle()
    expect(fake.called(GET)).toHaveLength(2)
  })

  it('an_older_view_is_dropped', async () => {
    const fake = fakeClient({ [GET]: () => wire(5, 'plan') })
    await mount(fake.client)
    act(() => fake.notice({ session_id: 's1', ...wire(4, 'default') }))
    expect(handle?.view.rev).toBe(5)
    expect(modeOf()).toBe('plan')
    act(() => fake.notice({ session_id: 's1', ...wire(6, 'auto') }))
    expect(handle?.view.rev).toBe(6)
    expect(modeOf()).toBe('auto')
  })

  it('a_notice_of_another_chat_is_ignored', async () => {
    const fake = fakeClient({ [GET]: () => wire(1, 'plan') })
    await mount(fake.client)
    act(() => fake.notice({ session_id: 's2', ...wire(9, 'auto') }))
    expect(handle?.view.rev).toBe(1)
    expect(modeOf()).toBe('plan')
  })

  it('answers with no option listed where a setting decides the requests', async () => {
    const view = { ...wire(0), options: [], auto_allow_level: true }
    const fake = fakeClient({ [GET]: () => ({ ...view, auto_allow: true }) })
    await mount(fake.client)
    expect(handle?.view).toMatchObject({ options: [], autoAllow: true })
  })

  it('answers null when the view lists no option, and with no harness', async () => {
    const fake = fakeClient({ [GET]: () => ({ ...wire(0), options: [] }) })
    const render = await mount(fake.client)
    expect(fake.called(GET)).toHaveLength(1)
    expect(handle).toBeNull()
    await render({ harness: null })
    await settle()
    expect(handle).toBeNull()
    expect(fake.called(GET)).toHaveLength(1)
    expect(fake.observers).toEqual([])
  })

  it('asks for the picked model’s options, and shows no other one’s', async () => {
    const answers = new Map<string, ReturnType<typeof deferred<unknown>>>()
    const fake = fakeClient({
      [GET]: (payload) => {
        const { model } = payload as { model: string }
        const answer = deferred<unknown>()
        answers.set(model, answer)
        return answer.promise
      },
      [SET]: (payload) => {
        const { model, value } = payload as { model: string; value: string }
        return wire(2, value, { model })
      },
    })
    const render = await mount(fake.client, { model: 'sol' })
    await act(async () =>
      answers.get('sol')?.resolve(wire(1, 'plan', { model: 'sol' })),
    )
    expect(handle?.view.model).toBe('sol')
    // Two picks in a row: the first one's answer comes last.
    await render({ model: 'luna' })
    const luna = answers.get('luna')
    await render({ model: 'astra' })
    await act(async () =>
      answers.get('astra')?.resolve(wire(1, 'auto', { model: 'astra' })),
    )
    await act(async () => luna?.resolve(wire(1, 'plan', { model: 'luna' })))
    expect(handle?.view.model).toBe('astra')
    expect(modeOf()).toBe('auto')
    await act(async () => handle?.pick('mode', 'plan'))
    await settle()
    expect(fake.called(SET)).toEqual([
      { session_id: 's1', id: 'mode', value: 'plan', model: 'astra' },
    ])
    // The notice has the last list seen of the agent: only a sign to ask.
    const asked = fake.called(GET).length
    act(() => fake.notice({ session_id: 's1', ...wire(9, 'default') }))
    expect(modeOf()).toBe('plan')
    expect(fake.called(GET)).toHaveLength(asked + 1)
  })

  it('goes on as before with a worker that does not know of models', async () => {
    const fake = fakeClient({ [GET]: () => wire(1, 'plan') })
    const render = await mount(fake.client, { model: 'sol' })
    expect(handle?.view).not.toHaveProperty('model')
    // Asked for the new one too: only the answer says that it makes no
    // difference, and what is shown stays.
    await render({ model: 'luna' })
    await settle()
    expect(modeOf()).toBe('plan')
    act(() => fake.notice({ session_id: 's1', ...wire(2, 'auto') }))
    expect(modeOf()).toBe('auto')
  })

  it('asks for a model that is known, or picked, only after the first question', async () => {
    const answers: Array<() => void> = []
    const fake = fakeClient({
      [GET]: (payload) => {
        const { model } = payload as { model?: string }
        const answer = deferred<unknown>()
        answers.push(() =>
          answer.resolve(wire(1, 'plan', model ? { model } : {})),
        )
        return answer.promise
      },
    })
    // The chat's model comes from its transcript, after the page opened it.
    const render = await mount(fake.client)
    await act(async () => answers[0]())
    expect(handle?.view).not.toHaveProperty('model')
    await render({ model: 'sol' })
    await act(async () => answers[1]())
    expect(handle?.view.model).toBe('sol')
    // Another one is picked before that answer: it still gets its own.
    await render({ model: 'luna' })
    await render({ model: 'astra' })
    await act(async () => answers[2]())
    await act(async () => answers[3]())
    expect(handle?.view.model).toBe('astra')
    expect(fake.called(GET)).toHaveLength(4)
  })

  it('asks again after each turn, in which an agent may learn a model', async () => {
    const fake = fakeClient({
      [GET]: () => wire(1, 'plan', { model: 'sol' }),
    })
    const render = await mount(fake.client, { model: 'sol', running: true })
    expect(fake.called(GET)).toHaveLength(1)
    await render({ running: false })
    expect(fake.called(GET)).toHaveLength(2)
  })

  it('repeats a read that failed after a model was picked', async () => {
    let up = true
    const fake = fakeClient({
      [GET]: (payload) => {
        if (!up) throw new Error('restarting')
        const { model } = payload as { model?: string }
        return wire(1, 'plan', model ? { model } : {})
      },
    })
    // Nothing so far said that the worker knows of models.
    const render = await mount(fake.client)
    up = false
    await render({ model: 'sol', running: true })
    await settle()
    expect(handle?.view).not.toHaveProperty('model')
    up = true
    await render({ model: 'sol', running: false })
    await settle()
    expect(handle?.view.model).toBe('sol')
    // The same after it was away.
    up = false
    await render({ model: 'luna', ready: false })
    await settle()
    up = true
    await render({ model: 'luna', ready: true })
    await settle()
    expect(handle?.view.model).toBe('luna')
  })

  it('drops a refusal of an option the picked model does not have', async () => {
    const fake = fakeClient({
      [GET]: (payload) => {
        const { model } = payload as { model: string }
        const view = wire(1, 'plan', { model })
        const fast = { id: 'fast', name: 'Fast', type: 'boolean', value: false }
        return model === 'sol'
          ? { ...view, options: [...view.options, fast] }
          : view
      },
      [SET]: () => {
        throw { code: 'invocation_failed', message: 'needs a paid plan' }
      },
    })
    const render = await mount(fake.client, { model: 'sol' })
    await act(async () => handle?.pick('fast', true))
    await settle()
    expect(handle?.error).toBe('needs a paid plan')
    await render({ model: 'luna' })
    await settle()
    expect(handle?.error).toBeNull()
  })

  it('drops it too when it arrives after the new model’s list', async () => {
    const refused = deferred<unknown>()
    const fake = fakeClient({
      [GET]: (payload) => {
        const { model } = payload as { model: string }
        return {
          ...wire(1),
          model,
          ...(model === 'luna' ? { options: [] } : {}),
        }
      },
      [SET]: () => refused.promise,
    })
    const render = await mount(fake.client, { model: 'sol' })
    await act(async () => handle?.pick('mode', 'plan'))
    await render({ model: 'luna' })
    await settle()
    await act(async () => refused.reject({ message: 'needs a paid plan' }))
    await settle()
    await render({ model: 'sol' })
    await settle()
    expect(handle?.view.model).toBe('sol')
    expect(handle?.error).toBeNull()
  })

  it('asks again on a notice also once the chat has no model any more', async () => {
    let mode = 'plan'
    const fake = fakeClient({
      [GET]: (payload) => {
        const { model } = payload as { model?: string }
        return wire(1, mode, model ? { model } : {})
      },
    })
    const render = await mount(fake.client, { model: 'sol' })
    await render({ model: null })
    await settle()
    mode = 'auto'
    act(() => fake.notice({ session_id: 's1', ...wire(2, 'auto') }))
    await settle()
    expect(modeOf()).toBe('auto')
  })
})
