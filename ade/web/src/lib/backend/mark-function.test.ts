import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { JsonValue } from '@/pages/Configuration/tabs/WorkersTab/api'
import {
  type LastingAnswer,
  loadMarkOffer,
  type MarkEffect,
  type MarkedCall,
  markFunction,
  undoMark,
} from './mark-function'

type Entry = Record<string, JsonValue>

/** The configuration worker's one entry, and the engine's function list. */
const engine = vi.hoisted(() => ({
  stored: null as unknown,
  lists: ['never', 'always_ask', 'needs_no_human'],
  functions: [] as {
    function_id: string
    namespace?: string
    metadata?: unknown
  }[],
  writes: 0,
  beforeWrite: null as (() => void) | null,
  refuse: null as unknown,
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (id: string, payload: { value?: unknown }) => {
      if (id === 'approval-gate::configuration-id') return { id: 'my-gate' }
      if (id === 'engine::functions::list')
        return { functions: engine.functions }
      if (id === 'configuration::get')
        return { value: structuredClone(engine.stored) }
      if (id === 'configuration::schema')
        return {
          schema: {
            properties: Object.fromEntries(engine.lists.map((l) => [l, {}])),
          },
        }
      if (id !== 'configuration::set') throw new Error(`unexpected call ${id}`)
      engine.beforeWrite?.()
      if (engine.refuse) throw engine.refuse
      const old_value = engine.stored
      engine.stored = structuredClone(payload.value)
      engine.writes++
      return { old_value, new_value: engine.stored }
    },
  }),
}))

const ENTRY: Entry = {
  default_mode: 'manual',
  rules: ['!approval::*', '!mail::purge'],
  never: ['db::drop'],
  always_ask: ['bank::*'],
  from_a_newer_gate: true,
}

const allow = (target: string): Entry => ({
  function: target,
  action: 'allow',
  rule_id: `needs-no-person:${target}`,
})
const withRules = (...rules: JsonValue[]) => [
  ...(ENTRY.rules as JsonValue[]),
  ...rules,
]

const LIST: MarkedCall = { functionId: 'mail::list', namespace: 'laptop' }
const MOVE: MarkedCall = { functionId: 'mail::move', namespace: 'laptop' }
/** Its worker says that a person must allow each call. */
const SEND: MarkedCall = { functionId: 'mail::send', namespace: 'laptop' }

const NOBODY = { needs_human: false }

function store(entry: Entry) {
  engine.stored = structuredClone(entry)
}

const NOTHING_ELSE: MarkEffect = {
  asksOff: [],
  answersOff: [],
  configurationDenied: false,
}

/** What the person reads before the answer is written. */
async function effect(call: MarkedCall, answer: LastingAnswer) {
  const offered = (await loadMarkOffer(call))[answer]
  if (typeof offered === 'string') throw new Error(`not offered: ${offered}`)
  return offered
}

/** The answer is saved, and this is what it changed. */
async function made(call: MarkedCall, answer: LastingAnswer) {
  const read = await effect(call, answer)
  const { change, notSaved } = await markFunction(call, answer, read)
  expect(notSaved).toBeNull()
  if (!change) throw new Error('nothing changed')
  return change
}

beforeEach(() => {
  // The catalog is kept for some seconds: every test reads it anew.
  vi.stubEnv('VITE_FUNCTIONS_LIST_CACHE_MS', '0')
  store(ENTRY)
  engine.lists = ['never', 'always_ask', 'needs_no_human']
  engine.functions = [
    { namespace: 'laptop', function_id: 'mail::list', metadata: NOBODY },
    { namespace: 'laptop', function_id: 'mail::move', metadata: NOBODY },
    { namespace: 'desk', function_id: 'mail::move', metadata: NOBODY },
    {
      namespace: 'laptop',
      function_id: 'mail::send',
      metadata: { needs_human: true },
    },
    {
      namespace: 'laptop',
      function_id: 'mail::wipe',
      metadata: { needs_human: 'each_time' },
    },
    {
      namespace: 'laptop',
      function_id: 'mail::odd',
      metadata: { needs_human: 'perhaps' },
    },
    { namespace: 'laptop', function_id: 'bank::pay' },
    { namespace: 'laptop', function_id: 'db::drop' },
    { namespace: 'laptop', function_id: 'shell::exec', metadata: NOBODY },
    { namespace: 'laptop', function_id: 'configuration::set' },
    { namespace: 'desk', function_id: 'mail::send' },
  ]
  engine.writes = 0
  engine.beforeWrite = null
  engine.refuse = null
})

describe('"always ask me"', () => {
  it('lists the bare id, for every namespace, and keeps the rest', async () => {
    await made(SEND, 'always_ask')
    expect(engine.stored).toEqual({
      ...ENTRY,
      always_ask: ['bank::*', 'mail::send'],
    })
  })

  it('takes away what "doesn\'t need me" wrote, in every namespace', async () => {
    await made(MOVE, 'runs_unasked')
    await made({ ...MOVE, namespace: 'desk' }, 'runs_unasked')
    await made(LIST, 'runs_unasked')
    await made(MOVE, 'always_ask')
    expect(engine.stored).toEqual({
      ...ENTRY,
      rules: withRules(allow('laptop/mail::list')),
      always_ask: ['bank::*', 'mail::move'],
    })
  })

  it("leaves a person's own lines about the function", async () => {
    const own: JsonValue[] = [
      'laptop/mail::send',
      { function: 'laptop/mail::send', action: 'allow', rule_id: 'mine' },
    ]
    store({
      ...ENTRY,
      rules: withRules(...own),
      needs_no_human: ['laptop/mail::send'],
    })
    await made(SEND, 'always_ask')
    expect(engine.stored).toMatchObject({
      rules: withRules(...own),
      needs_no_human: ['laptop/mail::send'],
    })
  })

  it('is offered for a function that runs anything, without a namespace too', async () => {
    const offer = await loadMarkOffer({ functionId: 'shell::exec' })
    expect(offer.always_ask).toEqual(NOTHING_ELSE)
  })

  it('is not offered by a gate without the list, nor for an id it would misread', async () => {
    const odd = await loadMarkOffer({ functionId: 'laptop/mail::send' })
    expect(odd.always_ask).toContain("can't name")
    engine.lists = ['never']
    expect((await loadMarkOffer(LIST)).always_ask).toContain('no list')
    expect(await markFunction(LIST, 'always_ask', NOTHING_ELSE)).toMatchObject({
      notSaved: expect.stringContaining('no list'),
      change: null,
    })
    expect(engine.writes).toBe(0)
  })
})

describe('"doesn\'t need me"', () => {
  it('writes one exact allow line after every other', async () => {
    await made(LIST, 'runs_unasked')
    expect(engine.stored).toEqual({
      ...ENTRY,
      rules: withRules(allow('laptop/mail::list')),
    })
  })

  it('takes the exact entry of that namespace off "always ask", and no other', async () => {
    store({
      ...ENTRY,
      always_ask: ['laptop/mail::list', 'desk/mail::list', 'a::b'],
    })
    await made(LIST, 'runs_unasked')
    expect(engine.stored).toMatchObject({
      always_ask: ['desk/mail::list', 'a::b'],
    })
  })

  it('changes nothing the second time', async () => {
    const read = await effect(MOVE, 'runs_unasked')
    await made(MOVE, 'runs_unasked')
    expect(await markFunction(MOVE, 'runs_unasked', read)).toMatchObject({
      notSaved: null,
      changed: false,
      change: null,
    })
    expect(engine.writes).toBe(1)
  })
})

describe('what the person reads', () => {
  const bare: Entry = { rules: ['!approval::*'] }

  it('is that nothing else changes, where nothing does', async () => {
    expect(await effect(LIST, 'runs_unasked')).toEqual(NOTHING_ELSE)
    expect(await effect(LIST, 'always_ask')).toEqual(NOTHING_ELSE)
  })

  it('names the entry that comes off', async () => {
    store({ ...ENTRY, always_ask: ['laptop/mail::move', 'desk/mail::move'] })
    expect(await effect(MOVE, 'runs_unasked')).toEqual({
      ...NOTHING_ELSE,
      asksOff: ['laptop/mail::move'],
    })
  })

  it('names the earlier answers that "always ask me" takes away', async () => {
    await made(MOVE, 'runs_unasked')
    await made({ ...MOVE, namespace: 'desk' }, 'runs_unasked')
    expect(await effect(MOVE, 'always_ask')).toEqual({
      ...NOTHING_ELSE,
      answersOff: ['laptop/mail::move', 'desk/mail::move'],
    })
  })

  it('says when configuration writes stop for agents', async () => {
    const stop = async (answer: LastingAnswer) =>
      (await effect(LIST, answer)).configurationDenied
    store(bare)
    expect(await stop('runs_unasked')).toBe(false)
    expect(await stop('always_ask')).toBe(true)
    for (const list of ['never', 'always_judge', 'needs_no_human']) {
      store({ ...bare, [list]: ['db::drop'] })
      expect(await stop('always_ask'), list).toBe(false)
    }
  })
})

describe('only what was read is written', () => {
  const nothingWritten = {
    notSaved: 'This changed meanwhile.',
    changed: true,
    change: null,
  }

  it.each<[string, MarkedCall, LastingAnswer, Entry]>([
    [
      'an entry of its own to come off',
      LIST,
      'runs_unasked',
      { always_ask: ['bank::*', 'laptop/mail::list'] },
    ],
    [
      'the lists emptied, so that this entry starts them again',
      SEND,
      'always_ask',
      { always_ask: [], never: [] },
    ],
    [
      'an answer to be taken away',
      LIST,
      'always_ask',
      { rules: withRules(allow('desk/mail::list')) },
    ],
  ])('not when there is now %s', async (_, call, answer, since) => {
    const read = await effect(call, answer)
    const now = { ...ENTRY, ...since }
    store(now)
    expect(await markFunction(call, answer, read)).toMatchObject(nothingWritten)
    expect(engine.stored).toEqual(now)
    expect(engine.writes).toBe(0)
  })

  it.each<[string, unknown]>([
    ['took back that it needs nobody', {}],
    ['now wants a person', { needs_human: true }],
    ['now wants one each time', { needs_human: 'each_time' }],
  ])('not when the worker %s', async (_, metadata) => {
    const read = await effect(LIST, 'runs_unasked')
    // The menu's list of functions is still kept, and says otherwise.
    vi.stubEnv('VITE_FUNCTIONS_LIST_CACHE_MS', '60000')
    engine.functions[0].metadata = metadata
    expect(await markFunction(LIST, 'runs_unasked', read)).toMatchObject({
      notSaved: expect.stringMatching(/^This changed meanwhile\. ./),
      change: null,
    })
    expect(engine.writes).toBe(0)
  })

  it('not on what another save left in between', async () => {
    const read = await effect(LIST, 'runs_unasked')
    const theirs = { ...ENTRY, always_ask: ['laptop/mail::list'] }
    engine.beforeWrite = () => {
      engine.beforeWrite = null
      store(theirs)
    }
    expect(await markFunction(LIST, 'runs_unasked', read)).toMatchObject({
      ...nothingWritten,
      notice: expect.stringContaining('Somebody else changed these settings'),
    })
    expect(engine.stored).toEqual(theirs)
  })

  it('but when only something else changed', async () => {
    const read = await effect(LIST, 'runs_unasked')
    store({ ...ENTRY, default_mode: 'auto', never: ['db::drop', 'x::y'] })
    expect(await markFunction(LIST, 'runs_unasked', read)).toMatchObject({
      notSaved: null,
    })
  })
})

describe('"doesn\'t need me" is not offered', () => {
  const refused = async (call: MarkedCall, why: string) => {
    expect((await loadMarkOffer(call)).runs_unasked).toContain(why)
    // Nor written, should somebody have read the question before.
    expect(
      await markFunction(call, 'runs_unasked', NOTHING_ELSE),
    ).toMatchObject({
      notSaved: `This changed meanwhile. ${(await loadMarkOffer(call)).runs_unasked}`,
      changed: false,
      change: null,
    })
    expect(engine.writes).toBe(0)
  }
  const onLaptop = (functionId: string): MarkedCall => ({
    functionId,
    namespace: 'laptop',
  })

  it('is offered otherwise', async () => {
    expect(await effect(LIST, 'runs_unasked')).toEqual(NOTHING_ELSE)
    expect(await effect(MOVE, 'runs_unasked')).toEqual(NOTHING_ELSE)
  })

  it('when its worker wants a person: that is set aside in Settings', () =>
    refused(
      SEND,
      'says that a person must allow each call. That is in Settings',
    ))

  it.each(['laptop/mail::list', 'mail::*', 'laptop/*'])(
    'when %s sets its mark aside already: its worker could not ask later',
    async (entry) => {
      store({ ...ENTRY, needs_no_human: [entry] })
      await refused(LIST, `"${entry}" under "Ignore a worker's mark"`)
    },
  )

  it.each([undefined, {}, { needs_human: null }, { read_only: true }])(
    'when its worker says nothing about a person: %j',
    async (metadata) => {
      engine.functions[0].metadata = metadata
      await refused(LIST, "doesn't say that it can run without a person")
    },
  )

  it('while a policy is set', async () => {
    store({ ...ENTRY, policy: { function_id: 'policy::check' } })
    await refused(LIST, 'A policy function decides here')
  })

  it('while "always ask" has the bare id, for every namespace', async () => {
    store({ ...ENTRY, always_ask: ['mail::list'] })
    await refused(LIST, '"mail::list" on your "always ask" list')
  })

  it('for a call without a namespace', () =>
    refused({ functionId: 'mail::list' }, 'names no namespace'))

  it('when no "always" counts for the call', () =>
    refused({ ...LIST, eachTime: true }, 'every time'))

  it.each(['mail::wipe', 'mail::odd'])(
    "when the worker's mark is one that nothing lifts: %s",
    (functionId) => refused(onLaptop(functionId), 'every time'),
  )

  it('because of its own namespace, and no other', async () => {
    const everyTime = { needs_human: 'each_time' }
    engine.functions.push(
      { namespace: 'desk', function_id: 'mail::list', metadata: everyTime },
      { namespace: 'desk', function_id: 'mail::far' },
    )
    expect(await effect(LIST, 'runs_unasked')).toEqual(NOTHING_ELSE)
    await refused({ ...LIST, namespace: 'desk' }, 'every time')
    // What the desk's worker says of its function says nothing of the laptop's.
    await refused(onLaptop('mail::far'), "isn't in the list")
    expect(
      await effect({ ...MOVE, namespace: 'desk' }, 'runs_unasked'),
    ).toEqual(NOTHING_ELSE)
  })

  it('when the caller says that no lasting answer is possible', () =>
    refused({ ...LIST, noLastingAnswer: true }, 'each time'))

  it.each(['shell::exec', 'configuration::set'])(
    'for what runs whatever it is given: %s',
    (functionId) =>
      refused(onLaptop(functionId), 'depends on what it is given'),
  )

  it('when a pattern on "always ask" covers it', () =>
    refused(onLaptop('bank::pay'), '"bank::*" on your "always ask"'))

  it.each(['db::drop', 'db::*'])('when "never" has %s', async (entry) => {
    store({ ...ENTRY, never: [entry] })
    await refused(onLaptop('db::drop'), `"${entry}" on your "never"`)
  })

  it.each<[string, JsonValue]>([
    ['a line it cannot read', ['!a::b', { function: 'x' }]],
    ['no list', 'mail::*'],
  ])('when the stored rules are %s', async (_, rules) => {
    store({ ...ENTRY, rules })
    await refused(LIST, "can't read its stored rules")
  })

  it('when there are no stored rules, whose place a list would take', async () => {
    const { rules: _, ...rest } = ENTRY
    store(rest)
    await refused(LIST, "can't read its stored rules")
  })

  it.each([
    'mail::*',
    'mail::l?st',
    'mail::[l]',
    'mail::{l}',
    'mail:: l',
    '!m::l',
  ])('for the id %s', async (functionId) => {
    engine.functions.push({ namespace: 'laptop', function_id: functionId })
    await refused(onLaptop(functionId), "can't name")
  })

  const last = { rules: ['!approval::*'], always_ask: ['laptop/mail::list'] }

  it('when it would take the last entry off all four lists', async () => {
    store(last)
    await refused(LIST, "It's the last entry on your lists.")
  })

  it.each<[string, Entry]>([
    ['always_ask', { always_ask: ['laptop/mail::list', 'a::b'] }],
    ['never', { never: ['db::drop'] }],
    ['always_judge', { always_judge: ['a::b'] }],
    ['needs_no_human', { needs_no_human: ['a::b'] }],
  ])('but it is while %s has another entry', async (_, other) => {
    store({ ...last, ...other })
    expect(await effect(LIST, 'runs_unasked')).toEqual({
      ...NOTHING_ELSE,
      asksOff: ['laptop/mail::list'],
    })
  })

  it('when the other entries went after the person read the question', async () => {
    store({ ...last, never: ['db::drop'] })
    const read = await effect(LIST, 'runs_unasked')
    store(last)
    expect(await markFunction(LIST, 'runs_unasked', read)).toMatchObject({
      notSaved: expect.stringContaining("It's the last entry on your lists."),
      change: null,
    })
    expect(engine.stored).toEqual(last)
  })

  it('for a function that is not registered', () =>
    refused(onLaptop('gone::away'), "isn't in the list"))
})

describe('undo', () => {
  it.each<[string, MarkedCall, LastingAnswer]>([
    ['an "always ask"', SEND, 'always_ask'],
    ['a "doesn\'t need me"', LIST, 'runs_unasked'],
  ])('takes back %s and leaves the other fields', async (_, call, answer) => {
    const change = await made(call, answer)
    const since = { ...(engine.stored as Entry), default_mode: 'auto' }
    store({ ...since, never: ['db::drop', 'new::one'] })
    expect(await undoMark(change)).toMatchObject({ notSaved: null })
    expect(engine.stored).toEqual({
      ...ENTRY,
      default_mode: 'auto',
      never: ['db::drop', 'new::one'],
    })
  })

  it('of the first "always ask" leaves the lists as empty as before', async () => {
    const before = { rules: ['!approval::*'] }
    store(before)
    await undoMark(await made(LIST, 'always_ask'), true)
    expect(engine.stored).toEqual(before)
  })

  it('that lets agents write configuration again waits for a yes to that', async () => {
    store({ rules: ['!approval::*'] })
    const change = await made(LIST, 'always_ask')
    const stored = engine.stored
    expect(await undoMark(change)).toMatchObject({ opens: true, made: false })
    expect(engine.stored).toEqual(stored)
    const undone = await undoMark(change, true)
    expect(undone).toMatchObject({ notSaved: null, made: true })
    expect(undone.opens).toBeUndefined()
    expect(engine.stored).toEqual({ rules: ['!approval::*'] })
  })

  it('goes by the lists as they are stored then', async () => {
    // Empty when the answer was given, and not any more.
    store({ rules: ['!approval::*'] })
    const first = await made(LIST, 'always_ask')
    store({ ...(engine.stored as Entry), never: ['db::drop'] })
    expect(await undoMark(first)).toMatchObject({ notSaved: null, made: true })

    // The other way round.
    store({ rules: ['!approval::*'], never: ['db::drop'] })
    const second = await made(LIST, 'always_ask')
    const { never: _, ...rest } = engine.stored as Entry
    store(rest)
    expect(await undoMark(second)).toMatchObject({ opens: true })
    expect(engine.stored).toEqual(rest)
  })

  it.each(['never', 'always_judge', 'needs_no_human'])(
    'goes at once while %s has an entry',
    async (list) => {
      store({ rules: ['!approval::*'], [list]: ['db::drop'] })
      const undone = await undoMark(await made(LIST, 'always_ask'))
      expect(undone).toMatchObject({ notSaved: null, made: true })
      expect(undone.opens).toBeUndefined()
    },
  )

  it('makes a function ask again that was on "always ask" before', async () => {
    const before = { ...ENTRY, always_ask: ['laptop/mail::list'] }
    store(before)
    const change = await made(LIST, 'runs_unasked')
    expect(engine.stored).not.toHaveProperty('always_ask')
    await undoMark(change)
    expect(engine.stored).toEqual(before)
  })

  it('puts an allow line back at its old place, before a later deny', async () => {
    await made(MOVE, 'runs_unasked')
    const rules = [
      ...((engine.stored as Entry).rules as JsonValue[]),
      '!mail::*',
    ]
    store({ ...(engine.stored as Entry), rules })
    const before = structuredClone(engine.stored)
    await undoMark(await made(MOVE, 'always_ask'))
    expect(engine.stored).toEqual(before)
  })

  it.each<[string, Entry]>([
    ['the rules', { rules: ['!new::*'] }],
    ['a list it changed', { always_ask: ['a::b'] }],
  ])('changes nothing when somebody changed %s since', async (_, since) => {
    store({ ...ENTRY, always_ask: ['laptop/mail::move', 'x::y'] })
    const change = await made(MOVE, 'runs_unasked')
    store({ ...(engine.stored as Entry), ...since })
    const now = structuredClone(engine.stored)
    const writes = engine.writes
    expect(await undoMark(change)).toMatchObject({
      notSaved: expect.stringContaining('changed since'),
    })
    expect(engine.stored).toEqual(now)
    expect(engine.writes).toBe(writes)
  })

  it('takes back an answer that another save crossed', async () => {
    engine.beforeWrite = () => {
      engine.beforeWrite = null
      store({ ...ENTRY, rules: withRules('!their::own') })
    }
    await undoMark(await made(LIST, 'runs_unasked'))
    expect(engine.stored).toEqual({
      ...ENTRY,
      rules: withRules('!their::own'),
    })
  })
})

describe('a save', () => {
  const save = async (call: MarkedCall) =>
    markFunction(call, 'runs_unasked', await effect(call, 'runs_unasked'))

  it('that is refused says why and changes nothing', async () => {
    engine.refuse = { code: 'SCHEMA_INVALID', message: 'rules' }
    expect(await save(LIST)).toEqual({
      notSaved: 'SCHEMA_INVALID: rules',
      notice: null,
      known: true,
      changed: false,
      made: false,
      change: null,
    })
    expect(engine.stored).toEqual(ENTRY)
  })

  it('is not made over a stricter entry that came in between', async () => {
    const theirs = { ...ENTRY, never: ['mail::*'] }
    engine.beforeWrite = () => {
      engine.beforeWrite = null
      store(theirs)
    }
    expect(await save(LIST)).toMatchObject({
      notSaved: expect.stringContaining('"mail::*" on your "never" list'),
      notice: expect.stringContaining('Check the lists.'),
      change: null,
    })
    expect(engine.stored).toEqual(theirs)
  })

  it('whose answer got lost is not called unsaved', async () => {
    engine.beforeWrite = () => {
      engine.beforeWrite = null
      store({ ...ENTRY, rules: withRules(allow('laptop/mail::list')) })
      throw new Error('timed out')
    }
    expect(await save(LIST)).toMatchObject({
      notSaved: null,
      notice: expect.stringContaining('got lost'),
      change: { before: { rules: ENTRY.rules } },
    })
  })

  it('that failed after a crossing offers no undo that could only refuse', async () => {
    const saves = [
      () => store({ ...ENTRY, rules: withRules('!their::own') }),
      () => {
        throw new Error('refused')
      },
    ]
    engine.beforeWrite = () => saves.shift()?.()
    expect(await save(LIST)).toMatchObject({
      // The first write stands, and it has the answer.
      notSaved: null,
      notice: expect.stringContaining('A change may be missing.'),
      made: true,
      change: null,
    })
  })
})
