import { describe, expect, it } from 'vitest'
import type { Conversation, Section } from '../src/api'
import { readKept } from '../src/list-options'
import { countOf, isNew, type ListPart, listed, notWrittenTo, rowsOf, staying } from '../src/lists'

const talk = (title: string, more: Partial<Conversation> = {}) =>
  ({
    id: title,
    title,
    kind: 'open',
    member: true,
    archived: false,
    muted: false,
    unread: 0,
    mentions: 0,
    last: null,
    at: 0,
    starred: false,
    section: null,
    ...more,
  }) as Conversation
const direct = (title: string, more: Partial<Conversation> = {}) =>
  talk(title, { kind: 'direct', last: {} as Conversation['last'], ...more })
const work: Section = { id: 's1', name: 'Work', order: 0 }
const all = { show: 'all', sort: 'recent' } as const
const unread = { show: 'unread', sort: 'recent' } as const
const shown = (parts: readonly ListPart[]) => parts.map((p) => `${p.title}: ${p.rows.map((c) => c.title).join(' ')}`)

describe('the parts of the list', () => {
  it('a conversation stands in one of them: starred, its section, or where it belongs', () => {
    const talks = [
      talk('general'),
      talk('launch', { starred: true, section: 's1' }),
      talk('qa', { section: 's1' }),
      direct('Bia', { section: 's1', at: 5 }),
      direct('Caio'),
    ]
    expect(shown(listed(talks, [work], all, null))).toEqual([
      'Starred: launch',
      'Work: Bia qa',
      'Channels: general',
      'Direct messages: Caio',
    ])
  })
  it('what is not used takes no room, and a section that is gone gives its rows back', () => {
    const talks = [talk('general', { section: 'gone' })]
    expect(shown(listed(talks, [work], all, null))).toEqual(['Channels: general', 'Direct messages: '])
  })
  it('a channel one is not in is there only while it is on screen, an archived one, too', () => {
    const talks = [talk('design', { member: false }), talk('old', { archived: true }), direct('Dani', { last: null })]
    expect(shown(listed(talks, [], all, null))).toEqual(['Channels: ', 'Direct messages: '])
    expect(shown(listed(talks, [], all, 'design'))[0]).toBe('Channels: design')
    expect(shown(listed(talks, [], all, 'old'))[0]).toBe('Channels: old')
    expect(shown(listed(talks, [], all, 'Dani'))[1]).toBe('Direct messages: Dani')
  })
  it('an archived channel stays while a change to its bookmarks was not saved', () => {
    const refused = { reason: 'This channel is archived.', links: [] }
    const talks = [talk('old', { archived: true, bookmarks_refused: refused }), talk('older', { archived: true })]
    expect(shown(listed(talks, [], all, null))[0]).toBe('Channels: old')
  })
  it('sorts by the last message, or by name as people read it', () => {
    const talks = [talk('zebra', { at: 9 }), talk('água', { at: 1 }), talk('b10', { at: 2 }), talk('b9', { at: 3 })]
    expect(shown(listed(talks, [], all, null))[0]).toBe('Channels: zebra b9 b10 água')
    expect(shown(listed(talks, [], { ...all, sort: 'name' }, null))[0]).toBe('Channels: água b9 b10 zebra')
  })
  it('folded it shows what is new and the one on screen', () => {
    const talks = [talk('a'), talk('b', { unread: 1 }), talk('c'), talk('d', { unread: 1, muted: true })]
    const [channels] = listed(talks, [], { ...all, sort: 'name' }, 'c')
    expect(rowsOf(channels, ['channels'], 'c').map((c) => c.title)).toEqual(['b', 'c'])
    expect(rowsOf(channels, [], 'c')).toHaveLength(4)
  })
})

describe('people nothing was written to', () => {
  const people = ['ana', 'bia', 'caio'].map((name) => ({ name, display_name: name }))
  const [me, bia, caio] = people
  const names = (all: readonly Conversation[]) =>
    notWrittenTo([bia, caio], all).map(({ person, conversation }) => `${person.name} ${conversation?.title ?? '-'}`)
  it('stand there once, with the conversation that was opened', () => {
    expect(names([])).toEqual(['bia -', 'caio -'])
    expect(names([direct('Bia', { people: [me, bia], last: null })])).toEqual(['bia Bia', 'caio -'])
  })
  it('are not there once something was written, or their conversation has a place of its own', () => {
    expect(names([direct('Bia', { people: [me, bia] })])).toEqual(['caio -'])
    expect(names([direct('Bia', { people: [me, bia], last: null, starred: true })])).toEqual(['caio -'])
    expect(names([direct('All', { people })])).toEqual(['bia -', 'caio -'])
  })
})

describe('unread only', () => {
  it('counts a muted one only when it calls the person', () => {
    expect(isNew(talk('a', { unread: 1 }))).toBe(true)
    expect(isNew(talk('a', { unread: 1, muted: true }))).toBe(false)
    expect(isNew(talk('a', { unread: 1, mentions: 1, muted: true }))).toBe(true)
    expect(isNew(direct('Bia', { unread: 1, mentions: 1, muted: true }))).toBe(false)
  })
  it('the number of a row is all that is unread, of a muted one only what calls the person, of an archived one none', () => {
    expect(countOf(talk('launch', { unread: 4, mentions: 1 }))).toBe(4)
    expect(countOf(talk('launch', { unread: 4, mentions: 1, muted: true }))).toBe(1)
    expect(countOf(direct('Bia', { unread: 4, mentions: 4, muted: true }))).toBe(0)
    expect(countOf(talk('launch', { unread: 4, archived: true }))).toBe(0)
  })
  it('a row that was read stays until one goes elsewhere', () => {
    const before = [talk('a', { unread: 1 }), talk('b', { unread: 1 }), talk('c')]
    const nowhere = { at: null, ids: new Set<string>() }
    const here = staying(nowhere, 'a', before)
    const read = [talk('a'), talk('b'), talk('c')]
    // Read, one by being on screen and the other from its menu.
    const still = staying(here, 'a', read)
    expect(still).toBe(here)
    expect(shown(listed(read, [], unread, 'a', still.ids))[0]).toBe('Channels: a b')
    const elsewhere = staying(still, 'c', read)
    expect(shown(listed(read, [], unread, 'c', elsewhere.ids))[0]).toBe('Channels: c')
  })
  it('one that comes while the person looks is there, too', () => {
    const here = staying({ at: null, ids: new Set() }, 'a', [talk('a'), talk('b')])
    expect([...here.ids]).toEqual([])
    const next = staying(here, 'a', [talk('a'), talk('b', { unread: 1 })])
    expect([...staying(next, 'a', [talk('a'), talk('b')]).ids]).toEqual(['b'])
  })
})

it('what this browser kept is read, whatever is there', () => {
  const nothing = { show: 'all', sort: 'recent', folded: [] }
  for (const text of [null, '', 'nonsense', '7', '{"show":1,"folded":"x"}']) expect(readKept(text)).toEqual(nothing)
  const kept = { show: 'unread', sort: 'name', folded: ['starred'] }
  expect(readKept(JSON.stringify(kept))).toEqual(kept)
})
