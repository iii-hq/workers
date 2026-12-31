import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { JsonValue } from '@/pages/Configuration/tabs/WorkersTab/api'
import {
  loadStoredDefaults,
  reasonOf,
  saveApprovalGateDefaults,
} from './approval-gate-config'
import {
  loadGateLists,
  saveGateListChanges,
  withGateListChanges,
} from './approval-gate-lists'

type Entry = Record<string, JsonValue>

/** The configuration worker: one entry, whole-value writes, the old value back. */
const worker = vi.hoisted(() => ({
  stored: null as unknown,
  schema: null as unknown,
  writes: [] as unknown[],
  /** Runs right before a write lands, as another writer would. */
  beforeWrite: null as (() => void) | null,
  /** What a write is answered with: the engine's errors are plain objects. */
  refuse: null as unknown,
  /** The entry can't be read from now on. */
  away: false,
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (id: string, payload: { value?: unknown }) => {
      if (id === 'approval-gate::configuration-id') return { id: 'my-gate' }
      expect(payload).toMatchObject({ id: 'my-gate' })
      if (worker.away) throw new Error('the engine is away')
      if (id === 'configuration::get')
        return { id: 'my-gate', value: structuredClone(worker.stored) }
      if (id === 'configuration::schema')
        return { id: 'my-gate', schema: worker.schema }
      if (id !== 'configuration::set') throw new Error(`unexpected call ${id}`)
      worker.beforeWrite?.()
      if (worker.refuse) throw worker.refuse
      const old_value = worker.stored
      worker.stored = structuredClone(payload.value)
      worker.writes.push(worker.stored)
      return { old_value, new_value: worker.stored }
    },
  }),
}))

const ENTRY: Entry = {
  default_mode: 'auto',
  rules: ['!approval::*', { function: 'a::b', action: 'allow' }],
  grant_reask_limit: 7,
  policy: { function_id: 'policy::check', timeout_ms: 1000 },
  never: ['shell::rm'],
  always_ask: ['mail::*', 'laptop/shell::exec'],
  needs_no_human: ['mail::draft'],
  from_a_newer_gate: { kept: [1, null] },
}

beforeEach(() => {
  worker.stored = structuredClone(ENTRY)
  worker.schema = {
    properties: { never: {}, always_ask: {}, needs_no_human: {} },
  }
  worker.writes = []
  worker.beforeWrite = null
  worker.refuse = null
  worker.away = false
})

describe('loading', () => {
  it('returns the lists as stored', async () => {
    expect(await loadGateLists()).toEqual({
      lists: {
        never: ['shell::rm'],
        always_ask: ['mail::*', 'laptop/shell::exec'],
        needs_no_human: ['mail::draft'],
      },
      known: { always_ask: true, needs_no_human: true },
    })
  })

  it('reads a missing list as empty, and says which ones the gate has', async () => {
    worker.stored = { default_mode: 'manual' }
    worker.schema = { properties: { never: {}, always_ask: {} } }
    expect(await loadGateLists()).toEqual({
      lists: { never: [], always_ask: [], needs_no_human: [] },
      known: { always_ask: true, needs_no_human: false },
    })
  })

  it.each([
    ['null', null],
    ['a list that is a string', { always_ask: 'mail::send' }],
    ['a list with something else in it', { always_ask: ['mail::send', 1] }],
  ])('fails on %s', async (_, value) => {
    worker.stored = value
    await expect(loadGateLists()).rejects.toThrow()
  })

  it('fails while the entry has no schema', async () => {
    worker.schema = null
    await expect(loadGateLists()).rejects.toThrow('not described')
  })
})

const add = (
  entry: string,
  list: 'always_ask' | 'needs_no_human' = 'always_ask',
) => saveGateListChanges([{ list, entry, listed: true }])
const remove = (entry: string, list: 'always_ask' | 'needs_no_human') =>
  saveGateListChanges([{ list, entry, listed: false }])
const CROSSED =
  'Somebody else changed these settings at the same moment. Check the lists.'

describe('saving', () => {
  it('changes the one list and keeps every other field', async () => {
    const result = await add('bank::pay')
    expect(worker.stored).toEqual({
      ...ENTRY,
      always_ask: ['mail::*', 'laptop/shell::exec', 'bank::pay'],
    })
    expect(result).toMatchObject({ notSaved: null, notice: null, missing: [] })
    expect(result.lists?.always_ask).toContain('bank::pay')
  })

  it('starts from the entry as it is stored by then', async () => {
    await loadGateLists()
    worker.stored = { ...ENTRY, always_ask: ['added::elsewhere'] }
    await add('bank::pay')
    expect(worker.stored).toMatchObject({
      always_ask: ['added::elsewhere', 'bank::pay'],
    })
  })

  it('takes one entry off and leaves the patterns', async () => {
    await remove('laptop/shell::exec', 'always_ask')
    expect(worker.stored).toEqual({ ...ENTRY, always_ask: ['mail::*'] })
  })

  it('leaves no field behind for a list that is empty', async () => {
    await remove('mail::draft', 'needs_no_human')
    const { needs_no_human: _, ...rest } = ENTRY
    expect(worker.stored).toEqual(rest)
  })

  it('writes nothing when nothing differs', async () => {
    await saveGateListChanges([
      { list: 'always_ask', entry: 'mail::*', listed: true },
      { list: 'needs_no_human', entry: 'mail::send', listed: true },
      { list: 'needs_no_human', entry: 'mail::send', listed: false },
    ])
    expect(worker.writes).toEqual([])
  })

  it.each([
    ['null', null],
    ['an unreadable list', { always_ask: ['a::b', { x: 1 }] }],
  ])('does not write over %s', async (_, value) => {
    worker.stored = value
    expect(await add('bank::pay')).toMatchObject({
      lists: null,
      notSaved: expect.any(String),
    })
    expect(worker.writes).toEqual([])
  })

  it('that is refused says why, and which change is not in the lists', async () => {
    worker.refuse = { code: 'SCHEMA_INVALID', message: 'always_ask' }
    expect(
      await saveGateListChanges([
        { list: 'always_ask', entry: 'mail::*', listed: true },
        { list: 'always_ask', entry: 'bank::pay', listed: true },
      ]),
    ).toMatchObject({
      notSaved: 'SCHEMA_INVALID: always_ask',
      notice: null,
      missing: [{ list: 'always_ask', entry: 'bank::pay', listed: true }],
      lists: { always_ask: ENTRY.always_ask },
    })
    expect(worker.stored).toEqual(ENTRY)
  })

  it('whose answer got lost is saved when the entry has it, and says so', async () => {
    worker.beforeWrite = () => {
      worker.beforeWrite = null
      worker.stored = { ...ENTRY, always_ask: ['bank::pay'] }
      throw new Error('timed out')
    }
    expect(await add('bank::pay')).toMatchObject({
      notSaved: null,
      missing: [],
      notice: expect.stringContaining('The answer to a save got lost.'),
      lists: { always_ask: ['bank::pay'] },
    })
  })

  it('whose answer got lost says so too when somebody replaced it since', async () => {
    worker.beforeWrite = () => {
      worker.stored = { ...ENTRY, always_ask: ['their::own'] }
      throw new Error('timed out')
    }
    expect(await add('bank::pay')).toMatchObject({
      notSaved: 'timed out',
      notice: expect.stringContaining('may be missing'),
      lists: { always_ask: ['their::own'] },
    })
  })

  it('that is refused loses no answer, whatever somebody else saved meanwhile', async () => {
    worker.beforeWrite = () => {
      worker.stored = { ...ENTRY, always_ask: ['their::own'] }
    }
    worker.refuse = { code: 'SCHEMA_INVALID', message: 'always_ask' }
    expect(await add('bank::pay')).toMatchObject({
      notSaved: 'SCHEMA_INVALID: always_ask',
      notice: null,
      lists: { always_ask: ['their::own'] },
    })
  })

  it('that got no answer is not called refused: it may arrive after the look', async () => {
    let arrives = () => {}
    worker.beforeWrite = () => {
      worker.beforeWrite = null
      arrives = () => {
        worker.stored = { ...ENTRY, always_ask: ['bank::pay'] }
      }
      throw { code: 'TIMEOUT', message: 'no answer' }
    }
    expect(await add('bank::pay')).toMatchObject({
      notSaved: 'TIMEOUT: no answer',
      known: false,
      lists: { always_ask: ENTRY.always_ask },
    })
    arrives()
    expect((await loadGateLists()).lists.always_ask).toEqual(['bank::pay'])
  })

  it('that was refused is known not to be saved', async () => {
    worker.refuse = { code: 'SCHEMA_INVALID', message: 'always_ask' }
    expect(await add('bank::pay')).toMatchObject({ known: true })
  })

  it('asks for the entries it was about, not for the same entry to the letter', async () => {
    worker.beforeWrite = () => {
      worker.beforeWrite = null
      worker.stored = {
        ...ENTRY,
        rules: [...(ENTRY.rules as JsonValue[])].reverse(),
        always_ask: ['bank::pay', 'their::own'],
        needs_no_human: [],
      }
      throw new Error('timed out')
    }
    expect(
      await saveGateListChanges([
        { list: 'always_ask', entry: 'bank::pay', listed: true },
        { list: 'needs_no_human', entry: 'mail::draft', listed: false },
      ]),
    ).toMatchObject({ notSaved: null, missing: [] })
  })

  it('of two clicks on one entry wants the last', async () => {
    worker.refuse = { code: 'SCHEMA_INVALID', message: 'x' }
    const result = await saveGateListChanges([
      { list: 'always_ask', entry: 'bank::pay', listed: true },
      { list: 'always_ask', entry: 'bank::pay', listed: false },
      { list: 'always_ask', entry: 'mail::send', listed: true },
    ])
    expect(result.missing).toEqual([
      { list: 'always_ask', entry: 'mail::send', listed: true },
    ])
  })

  it.each([new Error(''), { stacktrace: 'x' }, undefined, '', null])(
    'never fails without a reason: %s',
    (error) => expect(reasonOf(error)).toBe('No reason was given'),
  )

  it('knows nothing when the entry cannot be read afterwards', async () => {
    worker.beforeWrite = () => {
      worker.away = true
      throw new Error('timed out')
    }
    expect(await add('bank::pay')).toMatchObject({
      lists: null,
      notSaved: 'timed out',
      known: false,
      notice: expect.stringContaining('may be missing'),
      missing: [{ entry: 'bank::pay' }],
    })
  })

  it('knows that nothing was saved when the write was refused, or never made', async () => {
    worker.beforeWrite = () => {
      worker.away = true
    }
    worker.refuse = { code: 'NOT_REGISTERED', message: 'my-gate' }
    const refused = { lists: null, known: true, notice: null }
    expect(await add('bank::pay')).toMatchObject({
      ...refused,
      notSaved: 'NOT_REGISTERED: my-gate',
    })
    expect(await add('bank::pay')).toMatchObject({
      ...refused,
      notSaved: 'the engine is away',
    })
  })

  it('goes on after a write that failed', async () => {
    worker.refuse = 'no'
    await add('one::a')
    worker.refuse = null
    await add('two::b')
    expect(worker.stored).toMatchObject({
      always_ask: ['mail::*', 'laptop/shell::exec', 'two::b'],
    })
  })
})

describe('two writers', () => {
  it('keeps both of two changes made at once on this page', async () => {
    await Promise.all([
      add('one::a'),
      saveApprovalGateDefaults('manual', ['state::get']),
      add('two::b', 'needs_no_human'),
    ])
    expect(worker.stored).toEqual({
      ...ENTRY,
      default_mode: 'manual',
      rules: [
        ...(ENTRY.rules as JsonValue[]),
        { function: 'state::get', action: 'allow', modes: ['auto'] },
      ],
      always_ask: ['mail::*', 'laptop/shell::exec', 'one::a'],
      needs_no_human: ['mail::draft', 'two::b'],
    })
  })

  it('reads the lists only after a save that is still running', async () => {
    const saved = add('bank::pay')
    const read = loadGateLists()
    expect((await read).lists.always_ask).toContain('bank::pay')
    await saved
  })

  /** Another tab: its saves land right before ours, one per write of ours. */
  const crossWith = (...saves: ((stored: Entry) => unknown)[]) => {
    worker.beforeWrite = () => {
      const save = saves.shift()
      if (save) worker.stored = save(worker.stored as Entry)
    }
  }

  it('makes ours once more on what it replaced, and tells the person', async () => {
    crossWith(() => ({
      ...ENTRY,
      rules: ['!new::*', ...(ENTRY.rules as JsonValue[])],
      always_ask: ['their::own'],
    }))
    expect(await add('bank::pay')).toMatchObject({
      notSaved: null,
      notice: CROSSED,
      lists: { always_ask: ['their::own', 'bank::pay'] },
    })
    expect(worker.stored).toEqual({
      ...ENTRY,
      rules: ['!new::*', ...(ENTRY.rules as JsonValue[])],
      always_ask: ['their::own', 'bank::pay'],
    })
    expect(worker.writes).toHaveLength(2)
  })

  it('stops at the second crossing, and says that a change may be missing', async () => {
    crossWith(
      () => ({ ...ENTRY, always_ask: ['b1'] }),
      (stored) => ({ ...stored, rules: ['!late::*'] }),
      () => {
        throw new Error('a third write')
      },
    )
    expect(await add('bank::pay')).toMatchObject({
      notSaved: null,
      notice: `${CROSSED} A change may be missing.`,
      lists: { always_ask: ['b1', 'bank::pay'] },
    })
    expect(worker.writes).toHaveLength(2)
  })

  it('stops when the second write is refused, and shows what is stored', async () => {
    crossWith(
      () => ({ ...ENTRY, always_ask: ['b1'] }),
      () => {
        throw new Error('refused')
      },
    )
    expect(await add('bank::pay')).toMatchObject({
      // The first write is what is stored, and it has ours.
      notSaved: null,
      notice: `${CROSSED} A change may be missing.`,
      lists: { always_ask: ['mail::*', 'laptop/shell::exec', 'bank::pay'] },
    })
  })

  it('stores the other entry again where ours does not fit it', async () => {
    const theirs = { ...ENTRY, always_ask: 'not a list' }
    crossWith(() => theirs)
    expect(await add('bank::pay')).toMatchObject({
      notSaved: expect.stringContaining('not a list'),
      notice: CROSSED,
      missing: [{ entry: 'bank::pay' }],
    })
    expect(worker.stored).toEqual(theirs)
  })
})

it('saving the mode and the allowlist keeps every other field', async () => {
  await saveApprovalGateDefaults('full', ['state::get'])
  expect(worker.stored).toEqual({
    ...ENTRY,
    default_mode: 'full',
    rules: [
      ...(ENTRY.rules as JsonValue[]),
      { function: 'state::get', action: 'allow', modes: ['auto'] },
    ],
  })
})

it('applies changes in order, without touching the lists it was given', () => {
  const lists = { never: [], always_ask: ['a::b'], needs_no_human: [] }
  expect(
    withGateListChanges(lists, [
      { list: 'always_ask', entry: 'c::d', listed: true },
      { list: 'always_ask', entry: 'a::b', listed: false },
      { list: 'always_ask', entry: 'c::d', listed: true },
    ]).always_ask,
  ).toEqual(['c::d'])
  expect(lists.always_ask).toEqual(['a::b'])
})

describe('the mode and the allowlist', () => {
  it('are saved when both are there, in whatever order the rules stand', async () => {
    worker.beforeWrite = () => {
      worker.beforeWrite = null
      worker.stored = {
        ...ENTRY,
        default_mode: 'full',
        rules: [
          { function: 'b::b', action: 'allow', modes: ['auto'] },
          '!their::own',
          { function: 'a::a', action: 'allow', modes: ['auto'] },
        ],
      }
      throw new Error('timed out')
    }
    expect(
      await saveApprovalGateDefaults('full', ['a::a', 'b::b']),
    ).toMatchObject({
      notSaved: null,
      notice: expect.stringContaining('got lost'),
    })
  })

  it.each<[string, Entry]>([
    ['the mode', { default_mode: 'manual' }],
    ['the allowlist', { default_mode: 'full', rules: [] }],
  ])('are not saved when %s is another one', async (_, stored) => {
    worker.beforeWrite = () => {
      worker.stored = {
        ...ENTRY,
        rules: [{ function: 'a::a', action: 'allow', modes: ['auto'] }],
        ...stored,
      }
      throw new Error('timed out')
    }
    expect(await saveApprovalGateDefaults('full', ['a::a'])).toMatchObject({
      notSaved: 'timed out',
    })
  })

  it('are read after a save that is still running', async () => {
    const saved = saveApprovalGateDefaults('full', ['b::b', 'a::a'])
    expect(await loadStoredDefaults()).toEqual({
      defaultMode: 'full',
      allowlist: ['a::a', 'b::b'],
    })
    await saved
  })

  it('are never guessed', async () => {
    worker.stored = { rules: [] }
    // The gate takes a missing mode for manual.
    expect((await loadStoredDefaults()).defaultMode).toBe('manual')
    for (const stored of [null, { default_mode: 'yolo' }]) {
      worker.stored = stored
      await expect(loadStoredDefaults()).rejects.toThrow()
    }
  })
})
