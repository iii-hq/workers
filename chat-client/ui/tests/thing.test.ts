import { describe, expect, it } from 'vitest'
import type { Thing } from '../src/api'
import { assigned, checked, lanesNear, leadsTo, lookOf, named, partOf } from '../src/thing'

const thing = (more: Partial<Thing> = {}): Thing => ({
  kind: 'ticket',
  id: 't-1',
  key: 'WEB-31',
  title: 'Pictures',
  text: '',
  state: 'In progress',
  tone: 'info',
  url: '',
  lanes: [],
  marks: [],
  rows: [],
  ...more,
})
const mark = (name: string, tone: Thing['marks'][number]['tone']) => ({ name, tone })
const row = (name: string, value: number) => ({ name, value, shown: String(value) })

describe('where a card leads', () => {
  const here = 'http://100.64.0.7:3113/?x=1#/worker/chat-client/chat-client'
  it('opens what a browser may open, and nothing else', () => {
    expect(leadsTo('https://github.com/studio/site/pull/212', here)).toBe('https://github.com/studio/site/pull/212')
    expect(leadsTo('iii://storage/studio/plan.txt', here)).toBe('iii://storage/studio/plan.txt')
    for (const url of ['', 'not an address', 'javascript:alert(1)', 'file:///etc/passwd', 'data:text/html,x'])
      expect(leadsTo(url, here)).toBeNull()
  })
  it("leads to the page on the reader's own machine, not on that of whoever sent it", () => {
    expect(leadsTo('http://localhost:3113/#/worker/kanban/kanban-ticket?context=%7B%22id%22%3A1%7D', here)).toBe(
      'http://100.64.0.7:3113/?x=1#/worker/kanban/kanban-ticket?context=%7B%22id%22%3A1%7D',
    )
  })
  it('leaves another address of that machine as it is', () => {
    expect(leadsTo('http://localhost:8080/#/other', here)).toBe('http://localhost:8080/#/other')
  })
})

describe('what a card says', () => {
  it('knows the four kinds, and no name that only looks like one', () => {
    expect(lookOf('pull')).toEqual({ hue: 'blue', worker: 'GitHub' })
    for (const kind of ['deal', 'toString', '__proto__']) expect(lookOf(kind)).toBeNull()
  })
  it('names who has a ticket', () => {
    expect(assigned('Assigned to bia.s')).toBe('bia.s')
    expect(assigned('Nobody has it')).toBeNull()
  })
  it('says what did not pass before what did', () => {
    expect(checked([])).toBe('')
    expect(checked([mark('Tests', 'danger'), mark('Lint', 'warning'), mark('Build', 'success')])).toBe(
      '1 failed, 1 still running',
    )
    expect(checked([mark('Build', 'success')])).toBe('The check passed')
    expect(checked([mark('Build', 'success'), mark('Lint', 'success')])).toBe('All 2 checks passed')
    expect(checked([mark('Build', 'success'), mark('Docs', 'neutral')])).toBe('1 of 2 checks passed')
  })
  it('gives each row its part of the longest', () => {
    const rows = [row('a', 400), row('b', 100), row('c', 0), row('d', -5), row('e', 0.1)]
    expect(rows.map((r) => partOf(r.value, rows))).toEqual([100, 25, 0, 0, 1])
    expect(partOf(0, [row('a', 0)])).toBe(0)
  })
  it('is read as one line', () => {
    expect(named(thing())).toBe('Kanban, WEB-31, Pictures, In progress')
    expect(named(thing({ kind: 'rows', key: '', state: '' }))).toBe('Database, Pictures')
  })
})

describe('the lanes of a ticket', () => {
  it('are those around the one it is in', () => {
    expect(lanesNear(1, 3, 3)).toEqual([0, 2])
    expect(lanesNear(0, 5, 3)).toEqual([0, 2])
    expect(lanesNear(2, 5, 3)).toEqual([1, 3])
    expect(lanesNear(4, 5, 3)).toEqual([2, 4])
    expect(lanesNear(1, 2, 5)).toEqual([0, 1])
    expect(lanesNear(6, 9, 5)).toEqual([4, 8])
  })
})
