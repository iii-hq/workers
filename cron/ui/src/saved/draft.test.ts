import { describe, expect, it } from 'vitest'
import { validateCron } from '../lib/cron'
import { readSchedules } from '../lib/schedules'
import {
  createRequest,
  draftOf,
  EVERY_DAY,
  INTERVALS,
  localTime,
  newDraft,
  newId,
  problemOf,
  rebased,
  TEMPLATES,
  timesFor,
  updateRequest,
  withMode,
} from './draft'

const NOW = Date.UTC(2026, 11, 27, 12, 20)
const ZONE = 'Europe/Paris'
const filled = (over = {}) => newDraft(ZONE, NOW, { name: 'A', prompt: 'Do it', runsAs: 'model:m', ...over })
const problem = (over = {}, startsAgent = true) => problemOf(filled(over), { startsAgent, now: NOW })
const saved = (over: Record<string, unknown> = {}) => {
  const [schedule] = readSchedules({
    store: 'ready',
    schedules: [
      { id: 'a', origin: 'saved', name: 'A', expression: '0 0 9 * * Mon', timezone: ZONE, enabled: true, ...over },
    ],
  })
  if (!schedule) throw new Error('not read')
  return schedule
}

describe('when it runs', () => {
  it('writes each way of giving the times as an expression the worker takes', () => {
    expect(timesFor(filled({ time: '09:05', days: [4, 0] }))).toEqual({
      expression: '0 5 9 * * Mon,Fri',
      timezone: ZONE,
    })
    expect(timesFor(filled({ time: '16:00', days: EVERY_DAY })).expression).toBe('0 0 16 * * *')
    expect(timesFor(filled({ mode: 'once', runAt: '2026-12-31T08:09' }))).toEqual({
      expression: '0 9 8 31 12 * 2026',
      timezone: ZONE,
    })
    expect(timesFor(filled({ mode: 'expression', expression: ' 0 0 1 * * * ' })).expression).toBe('0 0 1 * * *')
  })

  it('keeps the gaps of an interval even: in UTC, and only lengths that fit', () => {
    const every = (minutes: number) => timesFor(filled({ mode: 'interval', minutes }))
    expect(every(1)).toEqual({ expression: '0 * * * * *', timezone: 'UTC' })
    expect(every(30).expression).toBe('0 */30 * * * *')
    expect(every(60).expression).toBe('0 0 * * * *')
    expect(every(360).expression).toBe('0 0 */6 * * *')
    for (const minutes of INTERVALS) {
      expect(minutes < 60 ? 60 % minutes : (1440 % minutes) + (minutes % 60), `${minutes}`).toBe(0)
      expect(validateCron(every(minutes).expression)).toBeNull()
    }
  })

  it('reads a saved one back into the same times', () => {
    for (const [description, expected] of [
      [
        { kind: 'every', every_ms: 1_800_000 },
        { mode: 'interval', minutes: 30 },
      ],
      [
        { kind: 'weekly', days: ['Mon'], times: ['09:00'], timezone: ZONE },
        { mode: 'fixed', time: '09:00', days: [0] },
      ],
      [
        { kind: 'once', at: Date.UTC(2026, 11, 31, 7, 0) },
        { mode: 'once', runAt: '2026-12-31T08:00' },
      ],
      // What the fields cannot say is shown as it is written.
      [
        { kind: 'every', every_ms: 5_000 },
        { mode: 'expression', expression: '0 0 9 * * Mon' },
      ],
      [{ kind: 'daily', times: ['09:00', '17:00'], timezone: ZONE }, { mode: 'expression' }],
      [{ kind: 'daily', times: ['09:00'], timezone: 'UTC' }, { mode: 'expression' }],
      // Every hour, at a quarter past.
      [{ kind: 'every', every_ms: 3_600_000, phase_ms: 900_000 }, { mode: 'expression' }],
      [{ kind: 'custom' }, { mode: 'expression' }],
    ] as const)
      expect(draftOf(saved({ description }), undefined, NOW)).toMatchObject(expected)
  })

  it('reads an instant on the clock of its timezone, over a change of the clock too', () => {
    expect(localTime(Date.UTC(2026, 6, 1, 22, 30), ZONE)).toBe('2026-07-02T00:30')
    expect(localTime(Date.UTC(2026, 11, 1, 22, 30), ZONE)).toBe('2026-12-01T23:30')
  })
})

describe('what is missing', () => {
  it('says it, one thing at a time', () => {
    expect(problem()).toBeNull()
    expect(problem({ name: ' ' })).toBe('Give it a name.')
    expect(problem({ prompt: '' })).toBe('Say what the agent should do.')
    expect(problem({ prompt: '', runsAs: '' }, false)).toBeNull()
    expect(problem({ runsAs: '' })).toContain('model')
    expect(problem({ runsAs: '', chat: 'main' })).toBeNull()
    expect(problem({ days: [] })).toContain('day')
    expect(problem({ timezone: 'Mars/Olympus' })).toContain('Mars/Olympus')
    // An interval has no timezone, and shows no field for it.
    expect(problem({ mode: 'interval', timezone: 'Mars/' })).toBeNull()
    expect(problem({ mode: 'expression', expression: 'every day' })).toContain('six fields')
  })

  it("measures a single time against its own timezone's clock", () => {
    // 13:20 in Paris, 21:20 in Tokyo.
    expect(problem({ mode: 'once', runAt: '2026-12-27T13:20' })).toBe('That time has passed.')
    expect(problem({ mode: 'once', runAt: '2026-12-27T13:21' })).toBeNull()
    expect(problem({ mode: 'once', runAt: '2026-12-27T21:00', timezone: 'Asia/Tokyo' })).toBe('That time has passed.')
    expect(problem({ mode: 'once', runAt: '' })).toContain('date')
    const before = filled({ mode: 'once', runAt: '2026-12-01T09:00' })
    const again = (over = {}) => problemOf({ ...before, ...over }, { startsAgent: true, now: NOW, before })
    expect(again({ name: 'Only renamed' })).toBeNull()
    expect(again({ runAt: '2026-12-02T09:00' })).toBe('That time has passed.')
  })
})

describe('what is asked of the worker', () => {
  it('makes one with a chat of its own, or in a chosen one', () => {
    expect(createRequest(filled({ time: '09:00', days: EVERY_DAY }), 'f'.repeat(32))).toEqual({
      id: 'f'.repeat(32),
      name: 'A',
      expression: '0 0 9 * * *',
      timezone: ZONE,
      enabled: true,
      target: { agent: { prompt: 'Do it', model: 'm' } },
    })
    expect(createRequest(filled({ runsAs: 'profile:ops:eu' }), 'i').target).toEqual({
      agent: { prompt: 'Do it', profile: 'ops:eu' },
    })
    // The chat keeps its own model.
    expect(createRequest(filled({ chat: 'main' }), 'i').target).toEqual({
      agent: { prompt: 'Do it', session_id: 'main' },
    })
  })

  it('does not lose a single time to a computer that was off or a run in progress', () => {
    expect(createRequest(filled({ mode: 'once' }), 'i')).toMatchObject({ missed: 'run_once', overlap: 'queue' })
    expect(createRequest(filled(), 'i')).not.toHaveProperty('missed')
    const written = (once: boolean) =>
      createRequest(filled({ mode: 'expression', expression: '0 0 9 1 1 * 2027', once }), 'i')
    expect(written(true)).toMatchObject({ missed: 'run_once', overlap: 'queue' })
    expect(written(false)).not.toHaveProperty('missed')
  })

  const open = (over: Record<string, unknown>, agent?: Record<string, unknown>) => {
    const schedule = saved(over)
    const draft = draftOf(schedule, agent, NOW)
    const before = { schedule, revision: 3, agent, draft }
    return { draft, change: (next = {}) => updateRequest({ ...draft, ...next }, before) }
  }

  it('changes only what was changed, and keeps what it does not show', () => {
    const agent = { prompt: 'Do it', model: 'm', chat: 'cron-a', each_run: 'new_chat', quiet: true }
    const { change } = open({ description: { kind: 'custom' } }, agent)
    expect(change()).toBeNull()
    expect(change({ name: 'B' })).toEqual({ id: 'a', revision: 3, name: 'B' })
    expect(change({ enabled: false })).toEqual({ id: 'a', revision: 3, enabled: false })
    expect(change({ prompt: 'Do more' })).toEqual({
      id: 'a',
      revision: 3,
      target: { agent: { prompt: 'Do more', model: 'm', each_run: 'new_chat', quiet: true } },
    })
    expect(change({ mode: 'interval', minutes: 15 })).toEqual({
      id: 'a',
      revision: 3,
      expression: '0 */15 * * * *',
      timezone: 'UTC',
    })
  })

  it('keeps a model it does not show when only the prompt is changed', () => {
    for (const agent of [
      { prompt: 'Do it', profile: 'ops', model: 'm' },
      { prompt: 'Do it', session_id: 'main', model: 'm' },
    ])
      expect(open({}, agent).change({ prompt: 'Do more' })?.target).toEqual({ agent: { ...agent, prompt: 'Do more' } })
  })

  it('keeps it too when a run becomes quiet, or gets a chat of its own', () => {
    const agent = { prompt: 'Do it', profile: 'ops', model: 'm' }
    const { change } = open({}, agent)
    expect(change({ quiet: true })?.target).toEqual({ agent: { ...agent, quiet: true } })
    expect(change({ eachRun: 'new_chat' })?.target).toEqual({ agent: { ...agent, each_run: 'new_chat' } })
    // Another choice is another model.
    expect(change({ runsAs: 'profile:dev', quiet: true })?.target).toEqual({
      agent: { prompt: 'Do it', profile: 'dev', quiet: true },
    })
  })

  it('does not lose what only an own chat has to one chosen meanwhile', () => {
    const before = filled()
    for (const over of [
      { quiet: true },
      { eachRun: 'new_chat' },
      { eachRun: 'fresh_session' },
      { runsAs: 'model:other' },
    ] as const)
      expect(rebased({ ...before, ...over }, before, { ...before, chat: 'main', runsAs: '' })).toEqual({
        ...before,
        ...over,
      })
  })

  it('leaves a profile behind when somebody else moved it to another harness', () => {
    const before = filled()
    const now = { ...before, harness: 'claude-code', runsAs: 'model:opus' }
    expect(rebased({ ...before, runsAs: 'profile:ops', quiet: true }, before, now)).toEqual({ ...now, quiet: true })
  })

  it('leaves out how a chat of its own is made when a chat is chosen', () => {
    const { change } = open({}, { prompt: 'Do it', model: 'm', each_run: 'new_chat' })
    expect(change({ chat: 'main' })?.target).toEqual({ agent: { prompt: 'Do it', session_id: 'main' } })
  })

  it('starts a chat for each run, or goes on in one again', () => {
    expect(createRequest(filled({ eachRun: 'new_chat' }), 'i').target).toEqual({
      agent: { prompt: 'Do it', model: 'm', each_run: 'new_chat' },
    })
    const { draft, change } = open({}, { prompt: 'Do it', model: 'm', each_run: 'new_chat' })
    expect(draft.eachRun).toBe('new_chat')
    expect(change({ eachRun: 'same_chat' })?.target).toEqual({
      agent: { prompt: 'Do it', model: 'm', each_run: 'same_chat' },
    })
  })

  it('sends false when quiet is switched off', () => {
    const agent = { prompt: 'Do it', model: 'm', quiet: true }
    const { change } = open({}, agent)
    expect(change({ quiet: false })?.target).toEqual({ agent: { ...agent, quiet: false } })
  })

  it('keeps fresh sessions on edits and drops them for a chosen chat', () => {
    const agent = { prompt: 'Do it', model: 'm', each_run: 'fresh_session' }
    const { draft, change } = open({}, agent)
    expect(draft.eachRun).toBe('fresh_session')
    expect(change({ prompt: 'Check it' })?.target).toEqual({ agent: { ...agent, prompt: 'Check it' } })
    expect(change({ chat: 'main' })?.target).toEqual({ agent: { prompt: 'Do it', session_id: 'main' } })
    expect(change({ eachRun: 'same_chat' })?.target).toEqual({
      agent: { prompt: 'Do it', model: 'm', each_run: 'same_chat' },
    })
    expect(change({ eachRun: 'new_chat' })?.target).toEqual({ agent: { ...agent, each_run: 'new_chat' } })
    expect(problem({ eachRun: 'fresh_session', prompt: ' /run this' })).toContain('fresh session')
  })

  it('leaves the stored check alone when editing a name, prompt, model or chat', () => {
    const only_if = JSON.parse('{"function_id":"acme::pending","input":{"id":9007199254740993}}')
    const { change } = open({}, { prompt: 'Do it', model: 'm', only_if })
    expect(change({ name: 'New' })).toEqual({ id: 'a', revision: 3, name: 'New' })
    expect(change({ prompt: 'Again' })?.target).toEqual({ agent: { prompt: 'Again', model: 'm' } })
    expect(change({ runsAs: 'model:n' })?.target).toEqual({ agent: { prompt: 'Do it', model: 'n' } })
    expect(change({ chat: 'main' })?.target).toEqual({ agent: { prompt: 'Do it', session_id: 'main' } })
  })

  it('sends an explicit removal and keeps the check with its input when rebasing an edit', () => {
    const only_if = { function_id: 'acme::pending', namespace: 'shop', input: { team: 3 } }
    const { draft, change } = open({}, { prompt: 'Do it', model: 'm', only_if })
    expect(change()).toBeNull()
    expect(change({ chat: 'main', onlyIf: undefined })?.target).toEqual({
      agent: { prompt: 'Do it', session_id: 'main', only_if: null },
    })
    const onlyIf = { functionId: 'acme::other', namespace: '', input: '' }
    expect(change({ onlyIf })?.target).toEqual({
      agent: { prompt: 'Do it', model: 'm', only_if: { function_id: 'acme::other' } },
    })
    const changedInput = { functionId: 'acme::pending', namespace: 'shop', input: '[7]' }
    expect(change({ onlyIf: changedInput })?.target).toEqual({
      agent: { prompt: 'Do it', model: 'm', only_if: { ...only_if, input: [7] } },
    })
    const now = { ...draft, onlyIf }
    expect(rebased({ ...draft, name: 'New' }, draft, now).onlyIf).toEqual(onlyIf)
    expect(rebased({ ...draft, onlyIf: undefined }, draft, now).onlyIf).toBeUndefined()
  })

  it('recognizes the saved check after the worker fills in or formats its input', () => {
    for (const [sent, input] of [
      ['', {}],
      ['null', {}],
      ['{"team":3}', { team: 3 }],
    ] as const) {
      const only_if = { function_id: 'acme::pending', input }
      const { change } = open({}, { prompt: 'Do it', model: 'm', only_if })
      expect(change({ onlyIf: { functionId: 'acme::pending', namespace: '', input: sent } })).toBeNull()
    }
  })

  it('is quiet when asked, and never with a command or in a chosen chat', () => {
    expect(createRequest(filled({ quiet: true }), 'i').target).toEqual({
      agent: { prompt: 'Do it', model: 'm', quiet: true },
    })
    expect(createRequest(filled({ quiet: true, eachRun: 'new_chat', chat: 'main' }), 'i').target).toEqual({
      agent: { prompt: 'Do it', session_id: 'main' },
    })
    expect(problem({ quiet: true, prompt: ' /compact' })).toContain('command')
    expect(problem({ quiet: true, prompt: '/compact', chat: 'main' })).toBeNull()
  })

  it('leaves the harness and its model alone', () => {
    const agent = { prompt: 'Do it', harness: 'claude-code', model: 'opus' }
    const { draft, change } = open({}, agent)
    expect(draft.harness).toBe('claude-code')
    expect(change({ quiet: true })?.target).toEqual({ agent: { ...agent, quiet: true } })
    // It has a default model of its own, so none has to be chosen.
    expect(problem({ harness: 'claude-code', runsAs: '' })).toBeNull()
    expect(open({}, { prompt: 'Do it', harness: 'iii', model: 'm' }).draft.harness).toBe('')
  })

  it('compares the times with what is saved, not with how they are shown', () => {
    const quarterPast = { kind: 'every', every_ms: 3_600_000, phase_ms: 900_000 }
    const { change } = open({ expression: '0 15 * * * *', timezone: 'UTC', description: quarterPast })
    expect(change({ expression: '0 0 * * * *' })).toMatchObject({ expression: '0 0 * * * *', timezone: 'UTC' })
    // The same times in other words are no change.
    const hourly = open({
      expression: '0 0 */1 * * *',
      timezone: ZONE,
      description: { kind: 'every', every_ms: 3_600_000 },
    })
    expect(hourly.draft.mode).toBe('interval')
    expect(hourly.change()).toBeNull()
    expect(hourly.change({ mode: 'expression' })).toBeNull()
  })

  it('protects a single time, and only while it is one', () => {
    const once = { expression: '0 0 9 31 12 * 2026', description: { kind: 'once', at: Date.UTC(2026, 11, 31, 8) } }
    const { change } = open(once)
    // Moved, it keeps what somebody chose for it.
    expect(change({ runAt: '2026-12-30T09:00' })).toEqual({
      id: 'a',
      revision: 3,
      expression: '0 0 9 30 12 * 2026',
      timezone: ZONE,
    })
    // Written as an expression it is still one time.
    expect(change({ mode: 'expression', expression: '0 0 9 30 12 * 2026' })).toEqual({
      id: 'a',
      revision: 3,
      expression: '0 0 9 30 12 * 2026',
      timezone: ZONE,
    })
    expect(change({ mode: 'expression', expression: '0,0 0 9 30 12 * 2027', once: true })).not.toHaveProperty('missed')
    expect(change({ mode: 'expression', expression: '0 0 9 30 12 *', once: false })).toMatchObject({ missed: 'skip' })
    expect(change({ mode: 'fixed' })).toMatchObject({ missed: 'skip', overlap: 'skip' })
    const weekly = open({ description: { kind: 'weekly', days: ['Mon'], times: ['09:00'], timezone: ZONE } })
    expect(weekly.change({ mode: 'once' })).toMatchObject({ missed: 'run_once', overlap: 'queue' })
    expect(weekly.change({ mode: 'expression', expression: '0 0 9 30 12 * 2026', once: true })).toMatchObject({
      missed: 'run_once',
    })
  })

  it("reads a time of day on the reader's clock once an interval becomes one", () => {
    const { draft } = open({ timezone: 'UTC', description: { kind: 'every', every_ms: 1_800_000 } })
    expect(withMode(draft, 'fixed', ZONE, NOW, draft)).toMatchObject({ mode: 'fixed', timezone: ZONE })
    expect(withMode(draft, 'expression', ZONE, NOW, draft).timezone).toBe('UTC')
    // The next hour, on that clock.
    expect(withMode(draft, 'once', 'Asia/Tokyo', NOW, draft).runAt).toBe('2026-12-27T22:00')
    // Somebody saved it in this one.
    const chosen = open({ timezone: 'Asia/Tokyo', description: { kind: 'every', every_ms: 1_800_000 } }).draft
    expect(withMode(chosen, 'fixed', ZONE, NOW, chosen).timezone).toBe('Asia/Tokyo')
    // Chosen in a new one, UTC stays UTC.
    expect(withMode(filled({ mode: 'interval', timezone: 'UTC' }), 'fixed', ZONE, NOW).timezone).toBe('UTC')
  })

  it('sees no change in what is only saved otherwise than typed', () => {
    expect(open({}, { prompt: 'Do it', model: 'm' }).change({ prompt: 'Do it\n ' })).toBeNull()
    // Moved into a chosen chat, it has no model any more.
    expect(open({}, { prompt: 'Do it', session_id: 'main' }).change({ runsAs: 'model:m' })).toBeNull()
  })

  it('keeps on a conflict only what was edited', () => {
    const before = filled({ prompt: 'Old', time: '09:00' })
    const now = { ...before, prompt: 'Theirs', enabled: false, timezone: 'UTC', days: [6] }
    expect(rebased({ ...before, name: 'Mine' }, before, now)).toEqual({ ...now, name: 'Mine' })
    // A time means nothing without its days and its clock.
    const moved = rebased({ ...before, time: '10:00' }, before, now)
    expect(moved).toMatchObject({ prompt: 'Theirs', enabled: false, time: '10:00', timezone: ZONE, days: before.days })
  })

  it('keeps what it runs as when it is taken out of a chat', () => {
    const before = filled({ chat: 'main', runsAs: 'model:m' })
    const now = { ...before, runsAs: '' }
    expect(rebased({ ...before, chat: '' }, before, now)).toEqual({ ...now, chat: '', runsAs: 'model:m' })
    // How a chat of its own is made is lost no more than its model.
    const quiet = { ...before, chat: '', quiet: true, eachRun: 'new_chat' } as const
    expect(rebased(quiet, { ...quiet, chat: 'main' }, now)).toEqual({ ...quiet, runsAs: 'model:m' })
  })

  it('never touches the target of one that calls a function', () => {
    expect(open({}).change({ name: 'B', prompt: 'x' })).toEqual({ id: 'a', revision: 3, name: 'B' })
  })

  it('makes ids the worker takes', () => {
    expect(newId()).toMatch(/^[0-9a-f]{32}$/)
    expect(newId()).not.toBe(newId())
  })

  it('offers examples that can be saved', () => {
    for (const { title, prompt, times } of TEMPLATES) expect(problem({ name: title, prompt, ...times })).toBeNull()
  })
})
