import { describe, expect, it } from 'vitest'
import { between, isLong, pressed } from '../src/answers'
import type { PersonRef, Question } from '../src/api'

const ana: PersonRef = { name: 'ana', display_name: 'Ana Souza' }
const bia: PersonRef = { name: 'bia', display_name: 'Bia Ramos' }
const caio: PersonRef = { name: 'caio', display_name: 'Caio Lima' }

const question = (more: Partial<Question> = {}): Question => ({
  question: 'When?',
  several: false,
  count: false,
  options: ['Thu', 'Fri', 'Mon'].map((text) => ({ text, mine: false, my_number: null, people: [], total: 0 })),
  waiting: [ana, bia],
  asked: 2,
  answered: 0,
  ...more,
})
const chosen = (q: Question) => q.options.map((o) => o.people.map((p) => p.name).join(' '))

describe('a press on a choice', () => {
  it('chooses, and nobody waits for that person any more', () => {
    const now = pressed(question(), ana, { option: 1, on: true })
    expect(chosen(now)).toEqual(['', 'ana', ''])
    expect(now.options[1].mine).toBe(true)
    expect(now.waiting).toEqual([bia])
    expect(now.answered).toBe(1)
  })

  it('lets the other one go where one is chosen, and keeps it where several are', () => {
    const one = pressed(pressed(question(), ana, { option: 1, on: true }), ana, { option: 2, on: true })
    expect(chosen(one)).toEqual(['', '', 'ana'])
    expect(one.answered).toBe(1)
    const both = pressed(pressed(question({ several: true }), ana, { option: 1, on: true }), ana, {
      option: 2,
      on: true,
    })
    expect(chosen(both)).toEqual(['', 'ana', 'ana'])
    expect(both.answered).toBe(1)
  })

  it('takes it back, and leaves what the others chose', () => {
    const before = question({
      options: question().options.map((o, i) => (i === 1 ? { ...o, mine: true, people: [caio, ana] } : o)),
      waiting: [],
      answered: 2,
    })
    const now = pressed(before, ana, { option: 1, on: false })
    expect(chosen(now)).toEqual(['', 'caio', ''])
    expect(now.answered).toBe(1)
    // The same press twice is one.
    expect(pressed(now, ana, { option: 1, on: false })).toEqual(now)
  })

  it('says how many, in the place of what was said before', () => {
    const before = question({
      count: true,
      options: question().options.map((o, i) => (i === 0 ? { ...o, people: [bia], total: 24 } : o)),
    })
    const one = pressed(before, ana, { option: 0, on: true, number: 3 })
    expect(one.options[0]).toMatchObject({ my_number: 3, total: 27 })
    const more = pressed(one, ana, { option: 0, on: true, number: 10 })
    expect(more.options[0]).toMatchObject({ my_number: 10, total: 34 })
    const other = pressed(more, ana, { option: 1, on: true })
    expect(other.options.map((o) => o.total)).toEqual([24, 1, 0])
    expect(pressed(other, ana, { option: 1, on: false }).options.map((o) => o.total)).toEqual([24, 0, 0])
  })

  it('of a choice that is not there changes nothing', () => {
    const before = question()
    expect(pressed(before, ana, { option: 7, on: true })).toBe(before)
  })
})

it('takes numbers from 1 to 999', () => {
  expect([0, -4, 1, 12.4, 999, 5000, Number.NaN].map(between)).toEqual([1, 1, 1, 12, 999, 999, 1])
})

it('gives long words more room', () => {
  expect(['Thu 15:00', 'Mon 11:00', 'None of these', 'Yes'].some(isLong)).toBe(false)
  expect(isLong('The one that Bia drew on Monday')).toBe(true)
  expect(isLong('Internationally')).toBe(true)
})
