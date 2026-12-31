import { describe, expect, it, test } from 'vitest'
import type { ActivityItem, LaterItem, Mark, Message, UnreadItem, Unreads } from '../src/api'
import { bringBack, changeOf, did, inPlaceOf, laterPlace, laterWords, place, wordsOf } from '../src/telling'
import { changed, follow, marked, summary } from '../src/unreads'

const who = (...names: string[]) => names.map((name) => ({ name, display_name: `${name} Lima` }))
const happened = (more: Partial<ActivityItem>) =>
  ({
    kind: 'mention',
    title: 'launch',
    conversation_kind: 'open',
    people: who('Caio'),
    emoji: [],
    ...more,
  }) as ActivityItem

test('what somebody did', () => {
  expect(did(happened({}))).toBe('named you in #launch')
  expect(did(happened({ kind: 'everyone' }))).toBe('named everyone in #launch')
  expect(did(happened({ kind: 'answer', own_thread: true }))).toBe('answered in your thread in #launch')
  expect(did(happened({ kind: 'answer', conversation_kind: 'direct' }))).toBe(
    'answered in a thread in a direct message',
  )
  expect(did(happened({ kind: 'keyword', word: 'billing' }))).toBe('wrote your word “billing” in #launch')
  const reacted = (...names: string[]) =>
    did(happened({ kind: 'reaction', emoji: ['🎉', '👍'], people: who(...names) }))
  expect(reacted('Dani')).toBe('reacted 🎉 👍 in #launch')
  expect(reacted('Dani', 'Caio')).toBe('and Caio reacted 🎉 👍 in #launch')
  expect(reacted('Dani', 'Caio', 'Bia', 'Ana')).toBe('and 3 others reacted 🎉 👍 in #launch')
})

test('people are named as the conversation names them', () => {
  const people = [{ name: 'ana', display_name: 'Ana Souza' }]
  const words = (text: string) => wordsOf({ text, files: [] }, people)
  expect(words('Hi @ana, **@Ana.** and @bia: ana@ana.dev x@ana')).toBe(
    'Hi @Ana Souza, @Ana Souza. and @bia: ana@ana.dev x@ana',
  )
  // Typed in full it is one name, not a name and a surname more.
  expect(words('Hi @Ana Souza, and @ana souza; not @Ana Souzada')).toBe(
    'Hi @Ana Souza, and @Ana Souza; not @Ana Souzada',
  )
  expect(wordsOf({ text: '', files: [{ name: 'a.pdf' }, { name: 'b.csv' }] as Message['files'] })).toBe('a.pdf, b.csv')
})

test('a direct message says with whom, unless the name stands beside it', () => {
  expect(place('open', 'launch')).toBe('#launch')
  expect(place('direct', 'Bia Ramos', 'Ana Souza')).toBe('direct message with Bia Ramos')
  expect(place('direct', 'Bia Ramos', 'Bia Ramos')).toBe('direct message')
  expect(place('direct', 'Notes to yourself', 'Ana Souza')).toBe('Notes to yourself')
})

describe('what somebody changed', () => {
  const people = [
    { display_name: 'Ana Souza', me: true },
    { display_name: 'Bia Ramos', me: false },
  ]
  const says = (happened: string) => changeOf(happened, people).says
  it('says "you" to who was added or removed', () => {
    expect(says('added Ana Souza')).toBe('added you')
    expect(says('added Bia Ramos, Ana Souza and Caio Lima')).toBe('added Bia Ramos, you and Caio Lima')
    expect(says('created #launch and added Bia Ramos and Ana Souza')).toBe(
      'created #launch and added Bia Ramos and you',
    )
    expect(says('removed Ana Souza')).toBe('removed you')
  })
  it('leaves what is about others, and names that two of them have', () => {
    for (const other of ['added Ana Souza Lima', 'renamed the channel to #ana', 'joined', 'left']) {
      expect(says(other)).toBe(other)
    }
    const twice = [...people, { display_name: 'Ana Souza', me: false }]
    expect(changeOf('added Ana Souza', twice).says).toBe('added Ana Souza')
  })
  it('gives what was written as what this channel is for on its own', () => {
    expect(changeOf('said what this channel is for: **All** of added Ana Souza', people)).toEqual({
      says: 'said what this channel is for: ',
      topic: '**All** of added Ana Souza',
    })
  })
})

const later = (more: Partial<LaterItem>): LaterItem => ({
  id: 'm1',
  message: null,
  gone: null,
  person: null,
  conversation: 'c1',
  title: 'launch',
  kind: 'open',
  text: null,
  saved: null,
  reminder: null,
  due: false,
  done: false,
  says: '',
  ...more,
})

describe('later', () => {
  it('says what it is', () => {
    expect(laterWords(later({ gone: 'deleted' }))).toBe('This message was deleted')
    expect(laterPlace(later({ gone: 'left', title: null, kind: null }))).toBe('')
    const own = later({ text: 'Call the printer', reminder: 5, conversation: null, title: null })
    expect([laterWords(own), laterPlace(own)]).toEqual(['Call the printer', 'to yourself'])
    expect(laterWords(later({ text: 'Answer iii://chat/m2 **today**' }))).toBe('Answer a message today')
  })
  it('what was removed comes back as it was', () => {
    expect(bringBack(later({ saved: 3, reminder: 5 }))).toEqual([
      { name: 'saved::set', payload: { message: 'm1', on: true, at: 3 } },
      { name: 'reminder::add', payload: { message: 'm1', at: 5, back: true } },
    ])
    expect(bringBack(later({ id: 'r1', text: 'Call', reminder: 5, conversation: null, done: true }))).toEqual([
      { name: 'reminder::add', payload: { id: 'r1', text: 'Call', at: 5, back: true } },
      { name: 'reminder::done', payload: { id: 'r1', done: true } },
    ])
  })
  it('the rows that were done with stay where they stood', () => {
    const rows = (ids: string) => [...ids].map((id) => ({ id }))
    const shown = (before: string, now: string, kept: string) =>
      inPlaceOf(rows(before), rows(now), new Set(kept))
        .map((r) => r.id)
        .join('')
    expect(shown('abcd', 'acd', 'b')).toBe('abcd')
    expect(shown('abcd', 'cd', 'ab')).toBe('abcd')
    expect(shown('abcd', 'bd', 'ac')).toBe('abcd')
    // One that came meanwhile, and one that another machine is done with.
    expect(shown('abc', 'xb', 'c')).toBe('xbc')
    expect(shown('abc', 'abc', '')).toBe('abc')
  })
})

const message = (id: string, seq: number, text = id) => ({ id, seq, text, at: seq }) as Message
const unread = (id: string, messages: Message[], more = 0, seen = 0): UnreadItem => ({
  conversation: { id, unread: messages.length + more, seen } as UnreadItem['conversation'],
  messages,
  more,
  last: messages.at(-1)?.seq ?? 0,
})
const answer = (...conversations: UnreadItem[]): Unreads => ({ conversations, more: 0, messages: 0 })
const shape = (all: ReturnType<typeof follow>) =>
  all.map((it) => `${it.conversation.id}${it.read ? ' read' : ''} ${it.messages.map((m) => m.id).join('')}`)

describe('unreads', () => {
  const [a, b] = [unread('a', [message('m', 1), message('n', 2)]), unread('b', [message('o', 1)])]
  it('keep their places while one looks, also once they are read', () => {
    const first = follow([], answer(a, b))
    const before: Mark[] = [{ conversation: 'a', seq: 0 }]
    const after = marked(first, new Set(['a']), before)
    expect(after[0].read).toEqual({ before: before[0] })
    // The worker says the same a moment later, and something else came.
    const more = follow(after, answer(unread('c', [message('p', 9)]), b))
    expect(shape(more)).toEqual(['a read mn', 'b o', 'c p'])
    expect(more[0].read).toEqual({ before: before[0] })
    // Read on another machine it is only said; undone, it is there again.
    expect(follow(more, answer(b))[2].read).toEqual({ before: null })
    expect(shape(follow(more, answer(b, a)))).toEqual(['a mn', 'b o', 'c read p'])
  })
  it('what was read on goes on being shown', () => {
    const all = Array.from({ length: 30 }, (_, i) => message(`m${i}`, i + 1))
    const [it] = follow([], answer(unread('a', all.slice(0, 20), 10)))
    const whole = [{ ...it, messages: all, more: 0, whole: true }]
    const [now] = follow(whole, answer(unread('a', all.slice(0, 20), 11)))
    expect([now.messages.length, now.more, now.whole]).toEqual([30, 1, true])
  })
  it('a message that changed is changed in place', () => {
    const all = follow([], answer(a, b))
    expect(changed(all, [message('x', 7)], ['y'])).toBe(all)
    expect(changed(all, [message('o', 1, 'other')], [])[1].messages[0].text).toBe('other')
    expect(shape([...changed(all, [], ['m'])])).toEqual(['a n', 'b o'])
  })
  it('counted in words', () => {
    expect(summary(6, 3)).toBe('6 new messages in 3 conversations')
    expect(summary(1, 1)).toBe('1 new message in 1 conversation')
  })
})
