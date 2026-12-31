import { describe, expect, it } from 'vitest'
import type { Conversation, Person } from '../src/api'
import { linkTo, readLink } from '../src/links'
import { daysAgo } from '../src/order'
import { matches, places } from '../src/places'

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
})

it('a day begins at midnight here', () => {
  const now = new Date(2027, 0, 2, 15, 30)
  expect(new Date(daysAgo(0, now))).toEqual(new Date(2027, 0, 2))
  expect(new Date(daysAgo(7, now))).toEqual(new Date(2026, 11, 26))
})
