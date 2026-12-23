/** The team's computers, read: which are on, whose they are, and what a new one may be. */
import { describe, expect, it } from 'vitest'
import {
  aboutText,
  type Computer,
  countText,
  firstOf,
  fullText,
  isSame,
  nameOf,
  nameProblem,
  noneText,
  placed,
  readComputers,
  readSizes,
  type Sizes,
  tallOf,
  whoseText,
} from '../src/model/computers'
import { computer, farm, sizes } from './computers'
import { at, iso, type Json, NOW } from './world'

const read = (all: Json[]): readonly Computer[] => readComputers({ computers: all })?.all ?? []
const one = (more: Json = {}): Computer => read([computer('studio', more)])[0]
const may = (no: Record<string, Json> = {}, disk: Json = {}) => readSizes(sizes(no, disk)) as Sizes

describe('a computer', () => {
  it('is on, off, or on its way, with the step iii cloud says', () => {
    expect(one()).toMatchObject({ power: 'on', since: at(0, 8, 41), step: null, opens: true, by: 'Ana' })
    expect(one({ state: 'starting', step: 'engine' })).toMatchObject({ power: 'coming', step: 2, fresh: false })
    expect(one({ state: 'creating' })).toMatchObject({ power: 'coming', step: null, fresh: true })
    expect(one({ state: 'stopping' }).power).toBe('going')
    // Its step is of a start: once it is on there is none.
    expect(one({ state: 'running', step: 'address' }).step).toBe(null)
  })
  it('that isn’t whole or that this version doesn’t know isn’t drawn', () => {
    expect(read([{ name: 'x' }, computer('y', { state: 'asleep' }), computer('z')]).map((c) => c.name)).toEqual(['z'])
    expect(readComputers({ no: 'computers' })).toBe(null)
  })
  it('says why it didn’t start, and nothing of what is paid', () => {
    const why = (code: string, message: string) => one({ state: 'failed', failure: { code, message } }).failure
    expect(why('COMPUTER_START_FAILED', 'It didn’t come up in time.')).toBe('It didn’t come up in time')
    expect(why('PLAN_LIMIT_REACHED', 'Your plan has no room for it: upgrade.')).toBe('Ask an owner of the team')
  })
  it('says what it is, and who goes in', () => {
    expect(aboutText(one(), may())).toBe('Medium, 4 GiB, 40 GiB of disk')
    expect(aboutText(one({ size: 'xlarge' }), null)).toBe('Xlarge, 16 GiB, 40 GiB of disk')
    expect(whoseText(one())).toBe('Only you go in.')
    expect(whoseText(one({ by: 'Leo' }))).toBe('Leo’s: only Leo goes in.')
    expect(whoseText(one({ by: 'Leo', access: 'team' }))).toBe('Leo made it. The whole team goes in.')
    expect(whoseText(one({ by: null, can: {} }))).toBe('Nobody goes in: whoever made it is gone.')
    // Who has no name comes by an address.
    expect(one({ created_by: { id: 'u', name: 'leo.long@acme.example' } }).by).toBe('leo.long')
  })
  it('is a step taller each time its memory doubles', () => {
    expect([2, 4, 8, 16, 32].map(tallOf)).toEqual([56, 72, 88, 104, 120])
    expect([0, 1, 64].map(tallOf)).toEqual([56, 56, 120])
  })
  it('is as it was on the screen, or it isn’t', () => {
    expect(isSame(one(), one())).toBe(true)
    expect(isSame(one(), one({ started_at: iso(NOW) }))).toBe(false)
    expect(isSame(one(), one({ state: 'stopped' }))).toBe(false)
    expect(isSame(one(), undefined)).toBe(false)
  })
})

describe('all of them', () => {
  it('are counted by what they do', () => {
    expect(countText(read(farm().computers))).toBe('1 on, 1 off')
    expect(countText(read(['creating', 'stopping', 'failed'].map((state) => computer(state, { state }))))).toBe(
      '1 starting, 1 turning off, 1 didn’t start',
    )
    expect(countText([])).toBe('none')
  })
  it('have the ones on first, and none moves afterwards', () => {
    const [a, b, c] = [computer('a', { state: 'stopped' }), computer('b'), computer('c')]
    const first = placed([], read([a, b]))
    expect(first).toEqual(['pc-b', 'pc-a'])
    const turned = placed(
      first,
      read([
        { ...a, state: 'running' },
        { ...b, state: 'stopped' },
      ]),
    )
    expect(turned).toEqual(first)
    expect(placed(turned, read([c, a]))).toEqual(['pc-c', 'pc-a'])
  })
  it('may be as many as the team may have', () => {
    const c = (n: number, most: number | null) => fullText({ all: read(farm().computers).slice(0, n), most }, 'Acme')
    expect([c(1, 2), c(2, null)]).toEqual([null, null])
    expect(c(2, 2)).toBe('Acme has all 2 computers it may have. Ask an owner of the team.')
    expect(c(1, 1)).toBe('Acme has the one computer it may have. Ask an owner of the team.')
    expect(c(0, 0)).toBe('Acme has no computers in iii cloud. Ask an owner of the team.')
  })
})

describe('a new one', () => {
  it('has a name iii cloud takes, that no other has', () => {
    const p = (name: string) => nameProblem(name, read(farm().computers), 'Acme')
    expect([p(''), p('ana-box'), p('a'.repeat(32))]).toEqual([null, null, null])
    expect(p('a'.repeat(34))).toBe('2 letters too long.')
    for (const bad of ['a--b', 'a-', 'caf\u00e9', 'a.b']) expect(p(bad)).toMatch(/^Small letters/)
    expect(p('studio')).toBe('Acme has one with this name.')
    expect(nameOf(' My New Box')).toBe('my-new-box')
  })
  it('begins with iii cloud’s size, or with the smallest there is', () => {
    const full = { code: 'MACHINES_FULL', message: 'Every machine is taken now.' }
    expect(firstOf(may())).toBe('small')
    expect(firstOf(may({ small: full }))).toBe('medium')
    expect(may({ small: full }).all[0].no).toBe('Every machine is taken now')
    const none = may(Object.fromEntries(may().all.map((s) => [s.size, full])))
    expect([firstOf(none), noneText(none)]).toEqual([null, 'Every machine is taken now.'])
    expect(noneText(may())).toBe(null)
    expect(noneText(may({}, { max_gib: 4 }))).toBe(
      'There is no room for the disk of another one. Ask an owner of the team.',
    )
  })
})
