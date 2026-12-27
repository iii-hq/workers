import { describe, expect, it } from 'vitest'
import { mergeDraft, openConflicts, takeStored } from './merge'

describe('mergeDraft', () => {
  it('keeps a change from elsewhere beside the one made in the form', () => {
    const base = { limit: 3, mode: 'fast', nested: { a: 1, b: 1 } }
    expect(
      mergeDraft(
        base,
        { ...base, limit: 5, nested: { a: 2, b: 1 } },
        { ...base, mode: 'slow', nested: { a: 1, b: 2 } },
      ),
    ).toEqual({
      value: { limit: 5, mode: 'slow', nested: { a: 2, b: 2 } },
      conflicts: [],
    })
  })

  it('reports a setting changed on both sides and keeps the draft', () => {
    expect(
      mergeDraft(
        { nested: { limit: 3 } },
        { nested: { limit: 5 } },
        { nested: { limit: 9 } },
      ),
    ).toEqual({
      value: { nested: { limit: 5 } },
      conflicts: [['nested', 'limit']],
    })
  })

  it('is no conflict when both sides chose the same value', () => {
    expect(mergeDraft({ limit: 3 }, { limit: 5 }, { limit: 5 })).toEqual({
      value: { limit: 5 },
      conflicts: [],
    })
  })

  it('adds and removes keys from both sides', () => {
    expect(
      mergeDraft(
        { mine: 1, theirs: 1, kept: 1 },
        { theirs: 1, kept: 1, added: 'form' },
        { mine: 1, kept: 1, other: 'elsewhere' },
      ),
    ).toEqual({
      value: { kept: 1, other: 'elsewhere', added: 'form' },
      conflicts: [],
    })
  })

  it('asks when one side removed what the other changed', () => {
    expect(mergeDraft({ limit: 3 }, {}, { limit: 9 })).toEqual({
      value: {},
      conflicts: [['limit']],
    })
  })

  it('takes a list as one setting', () => {
    expect(
      mergeDraft({ hosts: ['a'] }, { hosts: ['a', 'b'] }, { hosts: ['c'] }),
    ).toEqual({ value: { hosts: ['a', 'b'] }, conflicts: [['hosts']] })
  })

  it('merges an entry that is not an object', () => {
    expect(mergeDraft('a', 'a', 'b')).toEqual({ value: 'b', conflicts: [] })
    expect(mergeDraft('a', 'b', 'c')).toEqual({ value: 'b', conflicts: [[]] })
  })

  it('leaves env templates as they are written', () => {
    expect(
      mergeDraft(
        { port: '${PORT:1}', host: 'a' },
        { port: '${PORT:1}', host: 'b' },
        { port: '${PORT:2}', host: 'a' },
      ).value,
    ).toEqual({ port: '${PORT:2}', host: 'b' })
  })

  it('keeps a key named __proto__ a key', () => {
    const base = JSON.parse('{"__proto__":{"x":1},"limit":1}')
    const { value } = mergeDraft(base, { ...base, limit: 2 }, base)
    expect(JSON.stringify(value)).toBe('{"__proto__":{"x":1},"limit":2}')
  })
})

describe('openConflicts', () => {
  it('drops a conflict once both sides agree', () => {
    expect(openConflicts([['a']], [], { a: 1 }, { a: 1 })).toEqual([])
    expect(openConflicts([['a']], [], { a: 1 }, { a: 2 })).toEqual([['a']])
  })

  it('lists a setting once when a newer conflict covers it', () => {
    expect(
      openConflicts([['a', 'b']], [['a']], { a: { b: 1 } }, { a: 2 }),
    ).toEqual([['a']])
  })
})

describe('openConflicts with a wider one open', () => {
  it('keeps the wider one, so nothing in it is dropped unseen', () => {
    const base = { a: { y: 2, z: 5 } }
    const draft = { a: { x: 1 } }
    const stored = { a: { y: 3, z: 5 } }
    const { value, conflicts } = mergeDraft(base, draft, stored)
    expect(conflicts).toEqual([['a', 'y']])
    expect(openConflicts([['a']], conflicts, value, stored)).toEqual([['a']])
  })
})

describe('takeStored', () => {
  it('takes the whole object when the draft lacks it', () => {
    const stored = { db: { main: { host: 'a', port: 9 } } }
    expect(takeStored({ db: {} }, stored, ['db', 'main', 'port'])).toEqual(
      stored,
    )
    expect(takeStored({}, stored, ['db', 'main', 'port'])).toEqual(stored)
  })

  it('writes the stored value, or removes one that is not stored', () => {
    expect(takeStored({ a: 1, b: 1 }, { a: 2, b: 1 }, ['a'])).toEqual({
      a: 2,
      b: 1,
    })
    expect(takeStored({ a: 1, b: 1 }, { b: 1 }, ['a'])).toEqual({ b: 1 })
  })
})
