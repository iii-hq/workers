/** What waits between two environments, what each commit brought, and what is said of it. */
import { describe, expect, it } from 'vitest'
import type { Commit, Env, Project } from '../src/model/api'
import {
  asksYes,
  broughtAll,
  broughtBy,
  byPull,
  crossing,
  factsOf,
  isSame,
  needTitle,
  onlyIn,
  type Review,
  readReview,
  upSteps,
  upTitle,
  waysUp,
  wordsOf,
  yesTo,
} from '../src/model/up'
import { inside } from './inside'
import { MARK, planOf } from './up'
import type { Json } from './world'

const c = (sha: string, message = sha): Commit => ({ sha, message, author: 'Leo', at: 0 }) as unknown as Commit
const list = (...shas: string[]) => shas.map((s) => c(`${s}00000`))
const env = (name: string, more: Partial<Env> = {}): Env =>
  ({
    id: name,
    name,
    production: name === 'production',
    branch: name,
    trigger: 'push',
    url: 'https://shop.example',
    current: { number: 7, sha: '9900000' },
    ...more,
  }) as unknown as Env
const project = (envs: Env[], repository: string | null = 'acme/shop'): Project =>
  ({ id: 'shop', name: 'shop', repository, envs }) as unknown as Project
const way = (from: Env, to: Env) => ({ project: project([from, to]), from, to })
const review = (
  sha: string,
  edit: (of: ReturnType<typeof inside>) => void = () => undefined,
  more: Json = {},
  at = 'shop-prod',
): Review => {
  const of = inside()
  edit(of)
  return readReview(planOf(of, at, sha, more)) as Review
}

describe('the ways there are', () => {
  it('go from what is before production to it, and from the others to that one', () => {
    const [dev, stg, prod] = [env('dev'), env('staging'), env('production')]
    expect(waysUp(project([dev, prod, stg])).map((w) => `${w.from.name} ${w.to.name}`)).toEqual([
      'staging production',
      'dev staging',
    ])
  })
  it('need a repository, a branch each and a production', () => {
    const [stg, prod] = [env('staging'), env('production')]
    expect(waysUp(project([stg, prod], null))).toEqual([])
    expect(waysUp(project([prod]))).toEqual([])
    expect(waysUp(project([stg, env('dev')]))).toEqual([])
    expect(waysUp(project([env('staging', { branch: null }), prod]))).toEqual([])
  })
})

describe('what waits', () => {
  it('is what one runs and the other’s branch lacks, and nothing newer', () => {
    const x = crossing(list('a1', 'b2', 'c3', 'd4', 'e5'), list('z9', 'd4', 'e5'), 'b200000', 'd400000')
    expect(x.waiting.map((k) => k.sha)).toEqual(['b200000', 'c300000'])
    expect([x.more, x.base?.sha, x.only.map((k) => k.sha)]).toEqual([false, 'd400000', ['z900000']])
  })
  it('says that it doesn’t know the end when both lists end first', () => {
    const x = crossing(list('a1', 'b2'), list('z9'), 'a100000', 'z900000')
    expect([x.waiting.length, x.more, x.base]).toEqual([2, true, null])
  })
  it('knows only what serves where the other branch isn’t read', () => {
    const x = crossing(list('a1', 'b2', 'c3'), null, 'a100000', 'c300000')
    expect([x.waiting.length, x.more, x.only]).toEqual([2, false, []])
  })
  it('is nothing known where what runs isn’t in the list', () => {
    expect(crossing(list('a1'), list('a1'), 'f000000', null)).toEqual({ waiting: [], more: true, base: null, only: [] })
  })
  it('takes an id by its beginning, and never by too little of it', () => {
    expect([isSame('b27e0d4', 'b27e0d4c9'), isSame('b2', 'b27e0d4'), isSame(null, null)]).toEqual([true, false, false])
  })
  it('leaves what is only further back to a step of its own', () => {
    expect(onlyIn(list('d1', 'd2', 'a1'), list('a1', 'b2'), 'd100000').map((k) => k.sha)).toEqual([
      'd100000',
      'd200000',
    ])
    expect(onlyIn(list('a1'), list('a1'), 'a100000')).toEqual([])
  })
})

describe('what a commit brought', () => {
  it('is found by asking for half of what is left each time', () => {
    const all = list('a1', 'b2', 'c3', 'd4', 'e5', 'f6', 'a7', 'b8')
    const known = new Map<string, boolean>()
    const asked: string[] = []
    for (;;) {
      const found = broughtBy(all, (sha) => known.get(sha) ?? null)
      if (found.by) {
        expect(found.by.sha).toBe('c300000')
        break
      }
      const next = found.read[found.read.length - 1]
      asked.push(next)
      known.set(next, all.findIndex((x) => x.sha === next) <= 2)
    }
    expect(asked.length).toBe(3)
  })
  it('gives each fact to its own commit, once all that is asked for is read', () => {
    const waiting = ['b27e0d4', '6b12ef9', '77ac215', 'd41c08a', '2c90d1f'].map((s) => c(s))
    const got = broughtAll({ waiting, more: false }, review('b27e0d4'), (sha) => review(sha))
    expect([...got.by].map(([sha, facts]) => [sha, facts.map((f) => f.text)])).toEqual([
      ['77ac215', ['needs GIFT_CARD_SIGNING_KEY']],
      ['d41c08a', ['a new worker, gift-cards']],
      ['6b12ef9', ['the file sets its health check']],
    ])
    expect(got.read.length).toBeLessThanOrEqual(waiting.length)
  })
  it('says nothing where it isn’t read yet, nor of the last one of a list that ended first', () => {
    const waiting = list('a1', 'b2', 'c3')
    const r = review('b27e0d4')
    expect(broughtAll({ waiting, more: false }, r, () => null).by.size).toBe(0)
    expect(broughtAll({ waiting, more: true }, r, () => r).by.size).toBe(0)
  })
})

describe('the review', () => {
  it('has what is missing and who reads it, once, and the plan’s mark', () => {
    const r = review('b27e0d4')
    expect(r.lacks).toEqual([{ name: 'GIFT_CARD_SIGNING_KEY', readers: ['api', 'gift-cards'] }])
    expect([r.mark, r.blocks]).toEqual([MARK, []])
    expect(factsOf(r).filter((f) => f.stops).length).toBe(1)
  })
  it('says what the file changes in words, and only what is different', () => {
    expect(review('b27e0d4').replaces).toEqual([
      { setting: 'its health check', words: ['health check waits 5 s → 10 s'] },
    ])
    expect(wordsOf(null, { access: 'public' }, 'web')).toEqual(['its address is open to not set → public'])
    expect(wordsOf({ access: 'members' }, { access: 'public' }, 'web')).toEqual([
      'its address is open to members → public',
    ])
    expect(wordsOf({ a: { b: 1 }, c: [1, 2] }, { a: { b: 2 }, c: [1, 2] })).toEqual(['a b 1 → 2'])
  })
  it('tells another thing in the way by its reason, and never about what is paid', () => {
    const issue = (code: string, message: string) => ({ code, severity: 'block', kind: null, location: {}, message })
    const r = review('2c90d1f', undefined, {
      issues: [
        issue('NO_LOCK', 'There is no lock file.'),
        issue('PLAN_LIMIT', 'Your plan has 2 machines.'),
        { ...issue('NOTE', 'x'), severity: 'warn' },
      ],
    })
    expect(r.blocks).toEqual(['There is no lock file', 'Ask an owner of the team'])
  })
  it('never reads what it would cost', () => {
    expect(JSON.stringify(review('b27e0d4', undefined, { estimate: { monthly: 4242 } }))).not.toContain('4242')
  })
  it('sends a yes only to what is there', () => {
    const r = { makes: ['the database main'], replaces: [] }
    expect([yesTo(r), asksYes(r)]).toEqual([{ confirm_resources: true }, ['it makes the database main']])
    expect(yesTo(review('b27e0d4'))).toEqual({ confirm_overrides: true })
    expect(yesTo(null)).toEqual({})
  })
})

describe('in words', () => {
  const [stg, prod] = [env('staging'), env('production')]
  const x = (n: number, more = false) => ({
    waiting: list(...Array.from({ length: n }, (_, i) => `a${i}`)),
    more,
    base: null,
    only: [],
  })
  it('is how many wait, and how many of them are taken', () => {
    const w = way(stg, prod)
    expect([
      upTitle(w, x(5), 5),
      upTitle(w, x(1), 1),
      upTitle(w, x(5), 2),
      upTitle(w, x(30, true), 30),
      upTitle(w, x(0), 0),
      upTitle(w, x(0, true), 0),
    ]).toEqual([
      '5 commits wait in staging',
      '1 commit waits in staging',
      '2 of 5 commits to production',
      'More than 30 commits wait in staging',
      'Production has all of staging',
      'They can’t be compared',
    ])
  })
  it('names what is missing there', () => {
    const r = review('b27e0d4')
    expect([
      needTitle(prod, r),
      needTitle(prod, { ...r, lacks: [] }),
      needTitle(prod, { ...r, lacks: [], replaces: [] }),
      needTitle(prod, { ...r, blocks: ['x'] }),
      needTitle(prod, null),
    ]).toEqual([
      'It lacks one secret',
      'It waits there for a yes',
      'Production has what it needs',
      'Something stands in its way',
      'What production lacks isn’t known',
    ])
  })
  it('says what happens after: a pull request changes nothing, and who sends it then', () => {
    const titles = (w: ReturnType<typeof way>, r: Review | null) => upSteps(w, 5, r).map((s) => s.title)
    expect(titles(way(stg, prod), review('b27e0d4'))).toEqual([
      'A pull request opens on GitHub',
      'Somebody merges it there',
      'It waits for you here',
      'pnpm migrate runs first',
      'gift-cards is new, api changes',
      'It serves shop.example',
    ])
    const [first, merged, waits] = upSteps(way(stg, prod), 5, review('b27e0d4'))
    expect(first.detail).toBe('5 commits from staging into production. Production stays as it is.')
    expect(merged.detail).toBe('Then it goes up by itself.')
    expect(waits.detail).toBe('It has no value for GIFT_CARD_SIGNING_KEY and the file changes its health check.')
    expect(upSteps(way(stg, env('production', { trigger: 'ci' })), 5, null)[1].detail).toBe(
      'Then your CI sends it there.',
    )
  })
  it('has no pull request where both follow one branch', () => {
    const w = way(env('staging', { branch: 'main' }), env('production', { branch: 'main' }))
    expect(byPull(w)).toBe(false)
    expect(upSteps(w, 5, null).map((s) => s.title)).toEqual(['It serves shop.example'])
  })
})
