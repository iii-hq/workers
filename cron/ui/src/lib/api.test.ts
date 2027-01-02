import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  createSchedule,
  listAllSchedules,
  releaseScheduleCalls,
  scheduleSessionAllow,
  schedulesBefore,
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
  const sent = { sessionId: 's1', turnId: 't1' }
  type Held = Record<string, unknown> & { function_call_id: string }
  const held = (id: string, function_id: string, args?: Record<string, unknown>, turn_id = 't1'): Held => ({
    session_id: 's1',
    function_call_id: id,
    turn_id,
    function_id,
    arguments_excerpt: args,
    pending_at: 7,
  })
  const schedule = (id: string, turn_id?: string) => held(id, 'harness::observe', { function_id: 'cron::on-tick' }, turn_id)
  const observing = (id: string, rest: Record<string, unknown>) =>
    held(id, 'harness::observe', { function_id: 'cron::on-tick', ...rest })
  const registered =
    (...ids: string[]) =>
    () => ({ functions: ids.map((function_id) => ({ function_id })) })

  const removal = (id: string) => held(id, 'harness::unobserve', { id: 'sub_1' })

  const ofChat = { 'input.session_id': { $eq: 's1' } }
  /** What the page may observe, and the calls of it that reach the page. */
  const FILTERS: Record<string, unknown> = {
    'approval::on-pending-created': ofChat,
    'harness::on-turn-completed': ofChat,
    'engine::on-observers-changed': {
      'input.function_id': { $eq: 'cron::on-tick' },
      'input.state': { $eq: 'active' },
    },
  }

  /** A gate that already holds `waiting`, and a harness whose turn `turn_id` is
      `status`. `hold` and `end` are the events the two send, `active` the engine's as
      a schedule becomes so. The chat has the schedules named in `schedules`, which a
      test adds to; the engine reports each as `active`, or as `states` says, and one
      of another chat. */
  function stack({ waiting = [] as Held[], turn_id = 't1', status = 'running' } = {}) {
    const schedules = ['sub_1']
    const states = new Map<string, string>()
    const { host, call } = fakeHost({
      'engine::functions::list': registered('approval::approve-always', 'approval::list-pending', 'approval::resolve'),
      'approval::list-pending': () => ({ pending: waiting }),
      'approval::resolve': () => ({ resolved: true }),
      'harness::status': () => ({ turn_id, status }),
      'harness::observers::list': () => ({ observers: schedules.map((id) => tick(id)) }),
      'engine::observers::list': () => ({
        observers: ['sub_elsewhere', ...schedules].map((id) => ({
          id,
          function_id: 'cron::on-tick',
          target: { function_id: 'harness::observer::deliver' },
          state: states.get(id) ?? 'active',
        })),
      }),
    })
    const handlers = new Map<string, (event: unknown) => void>()
    const observed = new Map<string, string>()
    Object.assign(host.iii, {
      browserId: 'b1',
      on: (id: string, handler: (event: unknown) => void) => {
        handlers.set(`${id}::b1`, handler)
        return () => handlers.delete(`${id}::b1`)
      },
      observe: (source: { function_id: string; filters: unknown }, target: string) => {
        expect(source.filters).toEqual(FILTERS[source.function_id])
        observed.set(source.function_id, target)
        return () => observed.delete(source.function_id)
      },
    })
    const send = (id: string, event: unknown) => handlers.get(observed.get(id) ?? '')?.(event)
    return {
      host,
      call,
      observed,
      schedules,
      states,
      looks: () => call.mock.calls.filter(([id]) => id === 'harness::observers::list').length,
      hold: (row: Held) => send('approval::on-pending-created', { ...row, status: 'pending' }),
      active: (id: string) => {
        states.set(id, 'active')
        send('engine::on-observers-changed', { observer_id: id, function_id: 'cron::on-tick', state: 'active' })
      },
      end: (turn: string) =>
        send('harness::on-turn-completed', { session_id: 's1', turn_id: turn, status: 'completed', terminal: false }),
      answers: () => call.mock.calls.filter(([id]) => id === 'approval::resolve').map(([, payload]) => payload),
      released: () =>
        call.mock.calls.filter(([id]) => id === 'approval::resolve').map(([, payload]) => payload?.function_call_id),
    }
  }
  const listening = (observed: Map<string, string>, replaces = false) =>
    vi.waitFor(() =>
      expect([...observed.keys()].sort()).toEqual([
        'approval::on-pending-created',
        ...(replaces ? ['engine::on-observers-changed'] : []),
        'harness::on-turn-completed',
      ]),
    )

  it('calls nothing of the approval gate when no worker provides it', async () => {
    const { host, call } = fakeHost({ 'engine::functions::list': registered('state::get') })
    await releaseScheduleCalls(host, sent, {})
    expect(call.mock.calls.map(([id]) => id)).toEqual(['engine::functions::list'])
  })

  it('releases the call that makes the schedule as the gate reports it, and grants nothing for good', async () => {
    const { host, call, observed, hold, end, answers } = stack()
    const done = releaseScheduleCalls(host, sent, {})
    await listening(observed)
    hold(schedule('c1'))
    end('t1')
    await done
    expect(answers()).toEqual([{ session_id: 's1', function_call_id: 'c1', decision: 'allow', pending_at: 7 }])
    // One read of each, not a poll, and no lasting grant.
    expect(call.mock.calls.map(([id]) => id).sort()).toEqual([
      'approval::list-pending',
      'approval::resolve',
      'engine::functions::list',
      'harness::status',
    ])
    expect(observed.size).toBe(0)
  })

  it('releases a call that was held before the page listened', async () => {
    const { host, end, released } = stack({ waiting: [schedule('c1')] })
    const done = releaseScheduleCalls(host, sent, {})
    await vi.waitFor(() => expect(released()).toEqual(['c1']))
    end('t1')
    await done
  })

  it('answers an older gate, which lists no pending_at', async () => {
    const { pending_at: _, ...older } = schedule('c1')
    const { host, end, answers } = stack({ waiting: [older as Held] })
    const done = releaseScheduleCalls(host, sent, {})
    await vi.waitFor(() =>
      expect(answers()).toEqual([{ session_id: 's1', function_call_id: 'c1', decision: 'allow' }]),
    )
    end('t1')
    await done
  })

  it('releases the asked target, and the observer that is replaced', async () => {
    const { host, observed, schedules, hold, end, released } = stack()
    const had = await schedulesBefore(host, 's1')
    const done = releaseScheduleCalls(host, sent, { target: 'state::set', replaces: 'sub_1', had })
    await listening(observed, true)
    hold(held('new', 'harness::observe', { function_id: 'cron::on-tick', target: { function_id: 'state::set' } }))
    schedules.push('sub_2')
    hold(removal('old'))
    await vi.waitFor(() => expect(released()).toEqual(['new', 'old']))
    end('t1')
    await done
  })

  it('leaves every call the person did not ask for to the person', async () => {
    const others = [
      held('source', 'harness::observe', { function_id: 'session::on-message-added' }),
      observing('target', { target: { function_id: 'shell::exec' } }),
      // A target the page cannot read is not "no target".
      observing('target-list', { target: ['shell::exec', {}] }),
      observing('condition', { conditions: [{ function_id: 'shell::exec' }] }),
      held('other', 'harness::unobserve', { id: 'sub_other' }),
      held('call', 'shell::exec', {}),
      held('unread', 'harness::observe'),
      schedule('turn', 't0'),
    ]
    const { host, observed, schedules, hold, end, released } = stack({ waiting: others })
    const had = await schedulesBefore(host, 's1')
    const done = releaseScheduleCalls(host, sent, { replaces: 'sub_1', had })
    await listening(observed, true)
    // With the new schedule there, the asked removal goes, and it came last.
    schedules.push('sub_2')
    others.forEach(hold)
    hold(removal('asked'))
    await vi.waitFor(() => expect(released()).toEqual(['asked']))
    end('t1')
    await done
  })

  describe('the removal of the schedule that is replaced', () => {
    beforeEach(() => void vi.useFakeTimers())
    afterEach(() => void vi.useRealTimers())

    const DAY = 86_400_000
    /** Lets what the page began finish. */
    const settle = () => vi.advanceTimersByTimeAsync(0)
    const replacing = async (gate: ReturnType<typeof stack>, readable = true) => {
      const had = await schedulesBefore(gate.host, 's1')
      const done = releaseScheduleCalls(gate.host, sent, { replaces: 'sub_1', had })
      await listening(gate.observed, readable)
      return async () => {
        gate.end('t1')
        await done
      }
    }

    it('goes on the event that the new schedule is active, and not for one the chat had', async () => {
      const gate = stack()
      gate.schedules.push('sub_other')
      const finish = await replacing(gate)
      gate.hold(removal('old'))
      await settle()
      gate.active('sub_other')
      await settle()
      expect(gate.released()).toEqual([])
      gate.schedules.push('sub_2')
      gate.active('sub_2')
      await settle()
      expect(gate.released()).toEqual(['old'])
      await finish()
    })

    it("stays when the event is another chat's schedule", async () => {
      const gate = stack()
      const finish = await replacing(gate)
      gate.hold(removal('old'))
      await settle()
      gate.active('sub_elsewhere')
      await settle()
      // The one at the start, one as it was held, and one for the event.
      expect(gate.looks()).toBe(3)
      expect(gate.released()).toEqual([])
      await finish()
    })

    it('waits until the cron worker takes the new schedule, and stays when it refuses it', async () => {
      const gate = stack()
      const finish = await replacing(gate)
      gate.hold(schedule('new'))
      // The harness lists a schedule before the cron worker has answered for it.
      gate.states.set('sub_2', 'pending')
      gate.schedules.push('sub_2')
      gate.hold(removal('old'))
      await settle()
      gate.states.set('sub_2', 'error')
      gate.active('sub_elsewhere')
      await settle()
      gate.schedules.pop()
      expect(gate.released()).toEqual(['new'])
      // The agent tries again, with an expression the worker takes.
      gate.hold(schedule('again'))
      gate.states.set('sub_3', 'pending')
      gate.schedules.push('sub_3')
      gate.active('sub_elsewhere')
      await settle()
      expect(gate.released()).toEqual(['new', 'again'])
      gate.active('sub_3')
      await settle()
      expect(gate.released()).toEqual(['new', 'again', 'old'])
      await finish()
    })

    it('goes however late the new schedule comes, and is not looked at in between', async () => {
      const gate = stack()
      const finish = await replacing(gate)
      gate.hold(removal('old'))
      await vi.advanceTimersByTimeAsync(DAY)
      expect(gate.looks()).toBe(2)
      for (let other = 0; other < 50; other += 1) {
        gate.active('sub_elsewhere')
        await settle()
      }
      expect(gate.released()).toEqual([])
      gate.schedules.push('sub_2')
      gate.active('sub_2')
      await settle()
      expect(gate.released()).toEqual(['old'])
      await finish()
    })

    it('goes for a schedule the agent made before the page listened', async () => {
      const gate = stack()
      const had = await schedulesBefore(gate.host, 's1')
      // The message went, and the agent was faster than the page.
      gate.schedules.push('sub_2')
      const done = releaseScheduleCalls(gate.host, sent, { replaces: 'sub_1', had })
      await listening(gate.observed, true)
      gate.hold(removal('old'))
      await settle()
      expect(gate.released()).toEqual(['old'])
      gate.end('t1')
      await done
    })

    it('goes at once when the new schedule is there', async () => {
      const gate = stack()
      const finish = await replacing(gate)
      gate.schedules.push('sub_2')
      gate.active('sub_2')
      await settle()
      // Nothing is held: nothing to look for.
      expect(gate.looks()).toBe(1)
      gate.hold(removal('old'))
      await settle()
      expect(gate.released()).toEqual(['old'])
      expect(gate.looks()).toBe(2)
      await finish()
    })

    it('stays with the person when the schedules could not be read at the start', async () => {
      const gate = stack()
      const answer = gate.host.iii.call
      let fails = true
      gate.host.iii.call = (async (id: string, payload?: Record<string, unknown>) => {
        const response = await answer(id, payload)
        if (id === 'harness::observers::list' && fails) {
          fails = false
          throw new Error('timeout')
        }
        return response
      }) as typeof answer
      const finish = await replacing(gate, false)
      gate.schedules.push('sub_2')
      gate.hold(removal('old'))
      gate.hold(schedule('new'))
      await settle()
      expect(gate.released()).toEqual(['new'])
      await finish()
    })

    it('is answered once when the event and the list both bring it', async () => {
      const gate = stack({ waiting: [removal('old')] })
      const finish = await replacing(gate)
      gate.hold(removal('old'))
      await settle()
      gate.schedules.push('sub_2')
      gate.active('sub_2')
      await settle()
      expect(gate.released()).toEqual(['old'])
      await finish()
    })

    it('is answered once in a burst of events', async () => {
      const gate = stack()
      const finish = await replacing(gate)
      gate.hold(removal('old'))
      await settle()
      gate.schedules.push('sub_2')
      for (let event = 0; event < 5; event += 1) gate.active('sub_2')
      await settle()
      expect(gate.looks()).toBeGreaterThan(3)
      expect(gate.released()).toEqual(['old'])
      await finish()
    })

    it('is not looked at once the turn has ended', async () => {
      const gate = stack()
      const finish = await replacing(gate)
      gate.hold(removal('old'))
      await settle()
      const looks = gate.looks()
      await finish()
      expect(gate.observed.size).toBe(0)
      gate.schedules.push('sub_2')
      gate.active('sub_2')
      await vi.advanceTimersByTimeAsync(DAY)
      expect(gate.looks()).toBe(looks)
      expect(gate.released()).toEqual([])
    })

    it('stays when the turn ends while the page looks', async () => {
      const gate = stack()
      const finish = await replacing(gate)
      const answer = gate.host.iii.call
      let read = () => {}
      const reading = new Promise<void>((resolve) => {
        read = resolve
      })
      gate.host.iii.call = (async (id: string, payload?: Record<string, unknown>) => {
        if (id === 'engine::observers::list') await reading
        return answer(id, payload)
      }) as typeof answer
      gate.schedules.push('sub_2')
      gate.hold(removal('old'))
      await settle()
      await finish()
      read()
      await settle()
      expect(gate.released()).toEqual([])
    })
  })

  it("releases the form's schedule only as the form gave it", async () => {
    const target = { function_id: 'state::set' }
    const args = { expression: '0 0 9 * * *' }
    const { host, observed, hold, end, released } = stack()
    const done = releaseScheduleCalls(host, sent, { target: 'state::set', expression: '0 0 9 * * *' })
    await listening(observed)
    hold(observing('other-time', { target, args: { expression: '* * * * * *' } }))
    hold(observing('no-time', { target }))
    hold(observing('no-target', { args }))
    hold(observing('other-target', { args, target: { function_id: 'shell::exec' } }))
    hold(observing('target-list', { args, target: ['state::set', {}] }))
    hold(observing('condition', { args, target, conditions: [{ function_id: 'shell::exec' }] }))
    hold(observing('with-a-limit', { args, target, lifecycle: { max_fires: 3 } }))
    hold(observing('with-an-end', { args, target, lifecycle: { expires_in_ms: 60_000 } }))
    hold(observing('once', { args, target, once: true }))
    hold(observing('some-ticks', { args, target, filters: { 'input.minute': { $eq: 0 } } }))
    hold(observing('elsewhere', { args, target, namespace: 'other' }))
    hold(observing('words-of-its-own', { args, target, action: 'Report sent' }))
    hold(observing('one-more-schedule-arg', { args: { ...args, timezone: 'UTC' }, target }))
    hold(observing('as-given', { args, target, conditions: [], label: 'Daily', once: false }))
    hold(observing('as-given-spelled-out', { args, target, lifecycle: null, filters: {} }))
    end('t1')
    await done
    expect(released()).toEqual(['as-given', 'as-given-spelled-out'])
  })

  it("releases the form's schedule with the form's limit of runs, and no other", async () => {
    const args = { expression: '0 0 9 * * *' }
    const { host, observed, hold, end, released } = stack()
    const done = releaseScheduleCalls(host, sent, { expression: '0 0 9 * * *', maxFires: 3 })
    await listening(observed)
    hold(observing('no-limit', { args }))
    hold(observing('no-limit-spelled-out', { args, lifecycle: {} }))
    hold(observing('more-runs', { args, lifecycle: { max_fires: 30 } }))
    hold(observing('limit-as-words', { args, lifecycle: { max_fires: '3' } }))
    hold(observing('limit-and-an-end', { args, lifecycle: { max_fires: 3, expires_in_ms: 60_000 } }))
    hold(observing('limit-in-a-list', { args, lifecycle: [{ max_fires: 3 }] }))
    hold(observing('as-given', { args, lifecycle: { max_fires: 3 } }))
    end('t1')
    await done
    expect(released()).toEqual(['as-given'])
  })

  it("releases the form's schedule when its target is given what the form gave, and nothing else", async () => {
    const args = { expression: '0 0 9 * * *' }
    const given = { payload: { key: 'daily', value: { on: true, tags: ['a', 'b'] } }, event_into: '/cron_event' }
    const target = { function_id: 'state::set', ...given }
    const { host, observed, hold, end, released } = stack()
    const done = releaseScheduleCalls(host, sent, { target: 'state::set', expression: '0 0 9 * * *', given })
    await listening(observed)
    const withPayload = (payload: unknown) => ({ args, target: { ...target, payload } })
    hold(observing('other-payload', withPayload({ ...given.payload, key: 'other' })))
    hold(observing('more-in-the-payload', withPayload({ ...given.payload, scope: 'x' })))
    hold(observing('less-in-the-payload', withPayload({ key: 'daily' })))
    hold(observing('other-key', withPayload({ key: 'daily', on: given.payload.value })))
    hold(observing('shorter-list', withPayload({ key: 'daily', value: { on: true, tags: ['a'] } })))
    hold(observing('list-for-a-record', withPayload({ key: 'daily', value: [true, ['a', 'b']] })))
    hold(observing('record-for-a-list', withPayload({ key: 'daily', value: { on: true, tags: { 0: 'a', 1: 'b' } } })))
    // As the engine's JSON gives it: a key of its own, named like what every object has.
    hold(observing('inherited-name', withPayload(JSON.parse('{"key":"daily","__proto__":{}}'))))
    hold(observing('list-in-other-order', withPayload({ key: 'daily', value: { on: true, tags: ['b', 'a'] } })))
    hold(observing('no-payload', { args, target: { function_id: 'state::set', event_into: '/cron_event' } }))
    hold(observing('event-elsewhere', { args, target: { ...target, event_into: '/value' } }))
    hold(observing('one-more-field', { args, target: { ...target, action: { type: 'enqueue', queue: 'q' } } }))
    hold(observing('as-given', withPayload({ value: { tags: ['a', 'b'], on: true }, key: 'daily' })))
    end('t1')
    await done
    expect(released()).toEqual(['as-given'])
  })

  // The form's payload is what the gate would show of another: the copy cannot tell them apart.
  it.each([
    ['a value the gate replaced', { token: '<redacted>' }],
    ['a value too deep', { inner: '<max-depth>' }],
    ['a clipped text', { text: ['x'.repeat(256) + '…'] }],
    ['a number the page cannot tell from the next', { at: 2 ** 53 }],
  ])("leaves the form's schedule on its card when the gate shows %s", async (_, payload) => {
    const given = { payload, event_into: '/cron_event' }
    const { host, observed, hold, end, released } = stack()
    const done = releaseScheduleCalls(host, sent, { target: 'state::set', expression: '0 0 9 * * *', given })
    await listening(observed)
    hold(observing('shown-alike', { args: { expression: '0 0 9 * * *' }, target: { function_id: 'state::set', ...given } }))
    end('t1')
    await done
    expect(released()).toEqual([])
  })

  it('leaves the end of a schedule asked for in words to the agent', async () => {
    const { host, observed, hold, end, released } = stack()
    const done = releaseScheduleCalls(host, sent, {})
    await listening(observed)
    hold(observing('three-runs', { args: { expression: '0 0 9 * * *' }, lifecycle: { max_fires: 3 } }))
    hold(observing('once', { args: { expression: '0 0 9 * * *' }, once: true }))
    end('t1')
    await done
    expect(released()).toEqual(['three-runs', 'once'])
  })

  it('leaves what the target of a schedule asked for in words is given to the agent', async () => {
    const { host, observed, hold, end, released } = stack()
    const done = releaseScheduleCalls(host, sent, { target: 'state::set' })
    await listening(observed)
    hold(observing('elsewhere', { target: { function_id: 'state::set' }, namespace: 'other' }))
    hold(observing('with-a-payload', { target: { function_id: 'state::set', payload: { key: 'k' } } }))
    end('t1')
    await done
    expect(released()).toEqual(['with-a-payload'])
  })

  it('listens through the end of another turn, and to nothing after its own', async () => {
    const { host, observed, hold, end, released } = stack()
    const done = releaseScheduleCalls(host, sent, {})
    await listening(observed)
    end('t0')
    hold(schedule('during'))
    end('t1')
    await done
    hold(schedule('after'))
    expect(released()).toEqual(['during'])
  })

  it.each([
    ['ended before the page listened', { status: 'completed' }],
    ['was followed by another', { turn_id: 't2' }],
  ])('stops when the turn %s', async (_, turn) => {
    const { host, observed } = stack(turn)
    await releaseScheduleCalls(host, sent, {})
    expect(observed.size).toBe(0)
  })

  it('releases nothing when the message joined a turn that was running', async () => {
    const { host, call } = stack({ waiting: [schedule('c1')] })
    await releaseScheduleCalls(host, { sessionId: 's1' }, {})
    expect(call).not.toHaveBeenCalled()
  })

  it('goes on to the next call where the gate does not take its word for one', async () => {
    const { host, observed, hold, end, released } = stack()
    const answer = host.iii.call
    host.iii.call = (async (id: string, payload?: Record<string, unknown>) => {
      const response = await answer(id, payload)
      if (payload?.function_call_id === 'c1') throw new Error('not yours to answer')
      return response
    }) as typeof answer
    const done = releaseScheduleCalls(host, sent, {})
    await listening(observed)
    hold(schedule('c1'))
    hold(schedule('c2'))
    end('t1')
    await done
    expect(released()).toEqual(['c1', 'c2'])
  })
})

describe('listAllSchedules', () => {
  it('finds a schedule an agent made in an ordinary chat, with that chat as its owner', async () => {
    const { host } = fakeHost({
      'session::get': () => ({ meta: { title: 'Renamed chat' } }),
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
    const again = await listAllSchedules(host)
    expect(again.find((task) => task.observerId === 'sub_agent')?.sessionTitle).toBe('Renamed chat')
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
