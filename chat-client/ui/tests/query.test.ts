import { describe, expect, it, test } from 'vitest'
import type { Conversation, Filter, Person } from '../src/api'
import {
  chipLabel,
  daysAgo,
  goTo,
  looked,
  nothing,
  peopleFor,
  placesFor,
  put,
  remembered,
  snippet,
  standing,
  without,
} from '../src/query'

/** As the worker answers it for a query. */
const filter = (query: string, text: string, label: string, says: string, problem: string | null = null): Filter => {
  const start = query.indexOf(text)
  return { is: text.split(':')[0] as Filter['is'], text, label, says, start, end: start + text.length, problem }
}

describe('chips and words are one text', () => {
  const query = 'refund from:@bia has:file twice'
  const bia = filter(query, 'from:@bia', 'Bia', 'from Bia')
  const file = filter(query, 'has:file', 'file', 'with a file')

  it('a chip is taken out of it, changed in it, or put at its end', () => {
    expect(without(query, [bia])).toBe('refund has:file twice')
    expect(without(query, [bia, file])).toBe('refund twice')
    expect(put(query, 'from:@caio', bia)).toBe('refund from:@caio has:file twice')
    expect(put('refund', 'has:link')).toBe('refund has:link ')
    expect(put('  ', 'has:link')).toBe('has:link ')
    expect([bia, file].map(chipLabel)).toEqual(['From: Bia', 'Has: file'])
  })

  it('what the worker understood is followed while one goes on typing', () => {
    const at = (text: string) => standing(text, [bia, file]).map((f) => `${f.text} ${f.start}`)
    expect(at(`${query} and`)).toEqual(['from:@bia 7', 'has:file 17'])
    expect(at('a refund from:@bia has:file')).toEqual(['from:@bia 9', 'has:file 19'])
    // It is another one now, or gone.
    expect(at('refund from:@bianca has:file')).toEqual(['has:file 20'])
    expect(at('refund from:@bi')).toEqual([])
    expect(at('')).toEqual([])
  })

  it('why there is nothing', () => {
    expect(
      nothing(
        'refund from:@bia has:file',
        [bia, file].map((f) => ({ ...f })),
      ),
    ).toBe('Nothing for “refund” from Bia, with a file.')
    const alone = filter('from:@bia', 'from:@bia', 'Bia', 'from Bia')
    expect(nothing('from:@bia', [alone])).toBe('Nothing from Bia.')
    expect(nothing('refund', [])).toBe('Nothing for “refund”.')
    const nobody = filter('from:@zoe', 'from:@zoe', 'zoe', 'from zoe', 'Nobody on the team is called “zoe”.')
    expect(nothing('from:@zoe', [nobody])).toBe('Nobody on the team is called “zoe”.')
  })
})

test('the words are marked where they stand, whatever their accents', () => {
  expect(looked('Reunião -adiada "de amanhã" x')).toEqual(['reuniao', 'de amanha', 'x'])
  const marked = (text: string, ...words: string[]) =>
    snippet(text, words)
      .map((p) => (p.marked ? `[${p.text}]` : p.text))
      .join('')
  expect(marked('A reunião é amanhã', 'reuniao', 'uni')).toBe('A [reunião] é amanhã')
  const long = `${'word '.repeat(20)}the launch is here`
  expect(marked(long, 'launch')).toMatch(/^…(word )+the \[launch\] is here$/)
  expect(marked('nothing of it', 'launch')).toBe('nothing of it')
})

const person = (name: string, display_name: string, more: Partial<Person> = {}) =>
  ({ name, display_name, me: false, active: true, in_chat: true, ...more }) as Person
const talk = (title: string, kind: Conversation['kind'] = 'open', people: Person[] = [], archived = false) =>
  ({ id: title, title, kind, people, archived }) as unknown as Conversation

describe('where words lead', () => {
  const ana = person('ana', 'Ana Souza', { me: true })
  const bia = person('bia', 'Bia Ramos')
  const joao = person('joao', 'João Dias')
  const people = [ana, bia, joao, person('caio', 'Caio Lima', { in_chat: false })]
  const talks = [
    talk('old-launch', 'open', [], true),
    talk('pre-launch'),
    talk('launch'),
    talk('Bia Ramos', 'direct', [ana, bia]),
    talk('Bia, João', 'direct', [ana, bia, joao]),
  ]
  const names = (words: string) => {
    const found = goTo(talks, people, words)
    return [...found.conversations.map((c) => c.title), ...found.people.map((p) => p.display_name)]
  }

  it('to conversations and people, three at most, what begins with them first', () => {
    expect(names('launch')).toEqual(['launch', 'pre-launch', 'old-launch'])
    expect(names('#Laun')).toEqual(['launch', 'pre-launch', 'old-launch'])
    expect(names('joao')).toEqual(['Bia, João', 'João Dias'])
    // One who has not opened the chat can not be written to, and who has a conversation is there once.
    expect(names('caio')).toEqual([])
    expect(names('bia')).toEqual(['Bia Ramos', 'Bia, João'])
    expect(names('')).toEqual([])
  })

  it('and what a chip can be about', () => {
    expect(peopleFor(people, '@jo').map((p) => p.name)).toEqual(['joao'])
    expect(placesFor(talks, 'ana', '').map((p) => p.filter)).toEqual([
      'in:#old-launch',
      'in:#pre-launch',
      'in:#launch',
      'in:@bia',
    ])
    expect(placesFor([talk('Ana Souza', 'direct', [ana])], 'ana', 'ana')[0].filter).toBe('in:@ana')
  })
})

test('days are of the calendar', () => {
  expect(daysAgo(7, new Date(2027, 0, 3, 0, 30))).toBe('2026-12-27')
  expect(daysAgo(30, new Date(2027, 2, 31, 23, 59))).toBe('2027-03-01')
})

test('the last searches are kept once each', () => {
  expect(remembered(['a', 'b', 'c', 'd', 'e'], ' c ')).toEqual(['c', 'a', 'b', 'd', 'e'])
  expect(remembered(['a', 'b', 'c', 'd', 'e'], 'f  g')).toEqual(['f g', 'a', 'b', 'c', 'd'])
  expect(remembered(['a'], '  ')).toEqual(['a'])
})
