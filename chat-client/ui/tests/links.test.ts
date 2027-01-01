import { describe, expect, it } from 'vitest'
import type { Conversation, Person } from '../src/api'
import { asLink, hostOfLink, linkTo, pageAlone, readLink, storedAt, withBookmark, wordsOf } from '../src/links'
import { daysAgo } from '../src/order'
import { forwarded, matches, nameAll, places, wentTo } from '../src/places'

const page = 'http://localhost:3113/#/worker/chat-client/chat-client?context='
const link = (context: unknown) => page + encodeURIComponent(JSON.stringify(context))

describe('a link to a message', () => {
  it('is read wherever the console of who made it runs', () => {
    const to = { message: '0b0c-1', conversation: 'c_lT-M8', thread: 'r1' }
    expect(readLink(link(to))).toEqual(to)
    expect(readLink(link(to).replace('http://localhost:3113/', 'https://mac.example.com:8443/ade/'))).toEqual(to)
  })
  it('gives nothing but ids', () => {
    expect(readLink(link({ message: 'a b', conversation: '<img>' }))).toBe(null)
    expect(readLink(link({ message: 'm', join: 'iii.example.com', machines: true }))).toEqual({ message: 'm' })
    expect(readLink(link({ message: ['m'] }))).toBe(null)
    expect(linkTo('m')).toBe(null)
    expect(linkTo(null)).toBe(null)
  })
  it('is no other address, and no broken one', () => {
    for (const href of [
      'https://example.com/',
      'https://example.com/#/worker/kanban/kanban?context=%7B%7D',
      `javascript:alert(1)//${link({ message: 'm' })}`,
      `${page}%7B%22message`,
      `${page}%E0%A4%A`,
      link({ join: 'iii.example.com' }),
    ])
      expect(readLink(href)).toBe(null)
  })
})

it('once it is open the address is that of the page', () => {
  const hash = (href: string) => href.slice(href.indexOf('#'))
  expect(pageAlone(hash(link({ message: 'm1' })))).toBe('#/worker/chat-client/chat-client')
  for (const other of ['', '#/worker/chat-client/chat-client', '#/worker/kanban/kanban?context=%7B%7D']) {
    expect(pageAlone(other)).toBe(null)
  }
})

describe('where a message can go', () => {
  const person = (name: string, more: Partial<Person> = {}) =>
    ({ name, display_name: name, active: true, in_chat: true, me: false, ...more }) as Person
  const people = [person('ana', { me: true }), person('bia'), person('caio'), person('clara', { in_chat: false })]
  const conversation = (id: string, more: Partial<Conversation>) =>
    ({ id, title: id, kind: 'open', member: true, archived: false, blocked: null, at: 0, people: [], ...more }) as never
  const all = places(
    [
      conversation('general', { at: 1, main: true }),
      conversation('bia-and-me', { kind: 'direct', title: 'Bia Ramos', at: 5, people: [people[0], people[1]] }),
      conversation('old', { archived: true }),
      conversation('others', { member: false }),
      conversation('hiring', { kind: 'private', at: 3 }),
    ],
    people,
  )
  it('is where the person writes, the last used first, then who nothing was written to', () => {
    expect(all.map((p) => p.to)).toEqual(['bia-and-me', 'hiring', 'general', '@ana', '@caio'])
    expect(all.map((p) => p.open)).toEqual([false, false, true, false, false])
    expect(all[0].person?.name).toBe('bia')
  })
  it('is found by the words of its name', () => {
    const found = (query: string) => all.filter((p) => matches(p, query)).map((p) => p.to)
    expect(found('ra')).toEqual(['bia-and-me'])
    expect(found('#gen')).toEqual(['general'])
    expect(found('Bía R')).toEqual(['bia-and-me'])
    expect(found('zz')).toEqual([])
  })
  it('is named afterwards, and one can be opened', () => {
    expect(nameAll(all, [])).toBe('')
    expect(nameAll(all, ['general', 'hiring', 'bia-and-me'])).toBe('Bia Ramos, #hiring and #general')
    const to = (place: string, conversation = place) => ({ to: place, conversation })
    // Nothing was written to Caio before: their conversation is there only now.
    expect(wentTo(all, [to('@caio', 'new')], 'hiring')).toEqual({ names: 'caio', open: 'new' })
    expect(wentTo(all, [to('hiring')], 'hiring')).toEqual({ names: '#hiring', open: null })
    expect(forwarded('#hiring', true)).toBe('Forwarded to #hiring')
    expect(forwarded('#hiring', false)).toBe('Goes to #hiring once the server can be reached')
    expect(wentTo(all, [to('general'), to('hiring')], 'old')).toEqual({ names: '#hiring and #general', open: null })
    expect(wentTo(all, [], 'hiring')).toBeNull()
  })
})

it('a day begins at midnight here', () => {
  const now = new Date(2027, 0, 2, 15, 30)
  expect(new Date(daysAgo(0, now))).toEqual(new Date(2027, 0, 2))
  expect(new Date(daysAgo(7, now))).toEqual(new Date(2026, 11, 26))
})

describe('a link that is typed or pasted', () => {
  it('is one with or without its beginning', () => {
    expect(asLink(' https://example.com/a?b=c#d ')).toBe('https://example.com/a?b=c#d')
    expect(asLink('docs.example.com/plan')).toBe('https://docs.example.com/plan')
    expect(asLink('localhost:3113/#/x')).toBe('https://localhost:3113/#/x')
    expect(asLink('http://board/')).toBe('http://board/')
    expect(asLink('iii://storage/files/plan.pdf')).toBe('iii://storage/files/plan.pdf')
  })
  it('is none when it is words, or something that runs', () => {
    const none = [
      '',
      '  ',
      'plan',
      'the plan.',
      'javascript:alert(1)',
      'data:text/html,x',
      'file:///etc',
      'iii://',
      'mailto:a@example.com',
    ]
    for (const typed of none) expect(asLink(typed)).toBeNull()
  })
  it('without a title it is called by its site', () => {
    expect(hostOfLink('https://docs.example.com/plan')).toBe('docs.example.com')
    expect(hostOfLink('http://localhost:3113/#/x')).toBe('localhost:3113')
    // The site a browser goes to, whatever stands before or after it.
    expect(hostOfLink('https://example.com@other.example/')).toBe('other.example')
    expect(hostOfLink('https://other.example\\@example.com/')).toBe('other.example')
  })
})

it('to a file of Storage', () => {
  expect(storedAt('iii://storage/files/a%20b/plan.pdf')).toEqual({
    bucket: 'files',
    prefix: 'a b/',
    objectKey: 'a b/plan.pdf',
  })
  expect(storedAt('iii://storage/files')).toEqual({ bucket: 'files', prefix: '' })
  expect(storedAt('iii://other/files')).toBeNull()
})

it('a changed bookmark takes its place, or comes last when somebody took it away', () => {
  const [a, b, c] = ['a', 'b', 'c'].map((title) => ({ title, url: `https://example.com/${title}` }))
  expect(withBookmark([a, b], a, c)).toEqual([c, b])
  expect(withBookmark([b], a, c)).toEqual([b, c])
  expect(withBookmark([a], null, b)).toEqual([a, b])
})

it('a quote names its message in short', () => {
  expect(readLink('iii://chat/0b5c-1')).toEqual({ message: '0b5c-1' })
  expect(readLink('iii://chat/0b5c-1/more')).toBeNull()
  expect(readLink('iii://storage/files')).toBeNull()
})

it('a link says each name once', () => {
  expect(wordsOf('Ana Souza', 'Ana Souza', '0:48')).toBe('Ana Souza, 0:48')
  expect(wordsOf('#launch', 'Ana Souza', '0:48')).toBe('#launch, Ana Souza, 0:48')
  expect(wordsOf('#launch', undefined, null)).toBe('#launch')
})
