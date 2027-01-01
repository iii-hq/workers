/** What waits by repository, with the next steps to pick from: on a phone and on a wide page. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import type { Card, Person } from '../src/model/api'
import { card } from '../src/model/api'
import { type Step, stepOf, ticksOf, why } from '../src/model/say'
import { app, drafts, type Json, leave, pressed, read, shown, WIDE, type World, world } from './fake'

const ANA: Person = { login: 'ana', name: 'Ana', bot: false }
const waiting = (reason: string | null, over: Json = {}): Card => {
  const day = world().day['github::pending {}']
  const like = day.repos[0].items.find((c: Json) => c.number === 477)
  const { pr, ...rest } = over
  const waits = reason ? { ...like.waits, reason } : null
  return card({ ...like, ...rest, waits, pr: pr === null ? null : { ...like.pr, ...pr } }) as Card
}

describe('the next step', () => {
  const mine = { author: ANA }
  const draft = { ...mine, pr: { draft: true } }
  const CASES: [string, Card, Step | null][] = [
    ['a question to them', waiting('reply'), 'answer'],
    ['a question on their own draft', waiting('reply', draft), 'answer'],
    ['a question on an issue', waiting('reply', { kind: 'issue', pr: null }), 'answer'],
    ['a review asked of them', waiting('review'), 'review'],
    ['their own draft', waiting('draft', draft), 'drafts'],
    ['their own draft with conflicts', waiting('conflicts', draft), 'drafts'],
    ['their own draft somebody wants changed', waiting('changes', draft), 'drafts'],
    ['a check that failed', waiting('checks', mine), 'fix'],
    ['conflicts', waiting('conflicts', mine), 'fix'],
    ['a request for changes', waiting('changes', mine), 'fix'],
    ['one that can go in', waiting('ready', mine), 'merge'],
    ['an issue they have', waiting('assigned', { kind: 'issue', pr: null }), null],
    ['nothing', waiting(null), null],
  ]
  it.each(CASES)('%s', (_, of, step) => {
    expect(stepOf(of, ANA)).toBe(step)
  })
})

describe('a draft in a row', () => {
  const NONE = { total: 0, passed: 0, failed: 0, cancelled: 0, running: 0, broken: [] }
  const said = (checks: Json, pr: Json = {}) => {
    const of = waiting('draft', { author: ANA, pr: { draft: true, checks: { ...NONE, ...checks }, ...pr } })
    const { text, tone } = why(of, ANA)
    return `${text} (${tone})`
  }
  it('says how its checks stand', () => {
    expect(said({ total: 11, passed: 10, failed: 1 })).toBe('Draft, 1 of 11 checks failed (danger)')
    expect(said({ total: 18, passed: 16, running: 2 })).toBe('Draft, 2 of 18 checks running (muted)')
    expect(said({ total: 11, passed: 11 })).toBe('Draft, 11 checks passed (muted)')
    expect(said({ total: 1, passed: 1 })).toBe('Draft, 1 check passed (muted)')
    expect(said({ total: 11, passed: 11 }, { conflicts: true })).toBe('Draft, has conflicts (warning)')
    expect(said({})).toBe('Draft (muted)')
  })
})

/** How many of the marks passed, failed and still run. */
const marks = (of: readonly string[]) =>
  ['success', 'danger', 'attention'].map((t) => of.filter((x) => x === t).length).join(' ')

describe('the marks of the checks', () => {
  it.each([
    ['one each while they fit', [5, 1, 2], '5 1 2'],
    ['none', [0, 0, 0], '0 0 0'],
    ['one failed of many', [199, 1, 0], '7 1 0'],
    ['one failed and one runs, of many', [998, 1, 1], '6 1 1'],
    ['one passed of many', [1, 99, 0], '1 7 0'],
    ['one passed and one runs, of many that failed', [1, 98, 1], '1 6 1'],
    ['halves', [1, 5, 5], '1 4 3'],
    ['all of many', [40, 0, 0], '8 0 0'],
  ] as const)('%s', (_, [passed, failed, running], out) => {
    expect(marks(ticksOf(passed, failed, running))).toBe(out)
  })
})

let host: TestHost
afterEach(() => {
  if (!host) return
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

for (const [name, env, tag] of [
  ['a phone', {}, 'repos'],
  ['a wide page', WIDE, 'desk-list'],
] as const) {
  describe(`on ${name}`, () => {
    const open = async (w: World = drafts(), options: Json = {}) => {
      host = await app(w, { ...env, ...options })
      await host.mount('root')
      await host.settle()
    }
    const rows = () => host.items(tag) as Json[]
    const keys = () => rows().map((r) => r.key)
    const press = (t: string) => pressed(host, t)
    const steps = () => ['all', 'fix', 'answer', 'review', 'merge', 'drafts'].map((s) => host.prop(`step-${s}`, 'text'))

    it('has the drafts, with their checks at the end of the row', async () => {
      await open()
      const row = (n: number) => rows().find((r) => String(r.key).endsWith(`#${n}`)) as Json
      const end = (n: number) => [row(n).detail, marks(row(n).ticks), row(n).spoken, row(n).ticked, row(n).bare]
      expect(end(491)).toEqual(['Draft, 2 of 18 checks running', '7 0 1', '16 of 18 passed, 2 running', true, false])
      expect(end(215)).toEqual(['Draft, 1 of 11 checks failed', '7 1 0', '10 of 11 passed, 1 failed', true, false])
      expect(end(99)).toEqual(['Draft, has conflicts', '0 0 0', '', false, true])
      // An issue has none to say.
      expect([row(478).issue, row(478).bare]).toEqual([true, false])
    })

    it('says "no checks" only when that was read', async () => {
      const w = drafts()
      for (const r of w.day['github::pending {}'].repos)
        for (const c of r.items) if (c.number === 99) Object.assign(c.pr, { conflicts: false, unread: ['checks'] })
      await open(w)
      const row = rows().find((r) => r.key === 'acme/mailer#99') as Json
      expect([row.detail, row.bare, row.ticked]).toEqual(['Draft', false, false])
    })

    it('says that nothing waits in a repository only when that is known', async () => {
      const docs = async (change: (p: Json) => void, options: Json = {}) => {
        const w = drafts()
        change(w.day['github::pending {}'])
        await open(w, options)
        return rows().find((r) => r.key === 'acme/docs')?.many
      }
      expect(await docs(() => {})).toBe('nothing waits')
      await host.tick(1000)
      const storage = Object.fromEntries(host.storage)
      const NOT_ALL: ((p: Json) => void)[] = [
        (p) => (p.next = '2026-11-18T00:00:00Z'),
        (p) => (p.left_out = 3),
        (p) => (p.problems = [{ code: 'saml', message: 'SSO.' }]),
        (p) => (p.late = { code: 'offline', message: 'error connecting to api.github.com' }),
      ]
      for (const change of NOT_ALL) {
        host.dispose()
        expect(await docs(change)).toBe('none so far')
      }
      // What this device kept has no more rows than it had room for.
      host.dispose()
      const never = { 'github::pending': () => new Promise(() => {}) }
      expect(await docs(() => {}, { storage, calls: never })).toBe('none so far')
    })

    it('says nothing of what waits before it is read', async () => {
      let ends = () => {}
      const answer = drafts().day['github::pending {}']
      const slow = () => new Promise((ok) => (ends = () => ok(answer)))
      await open(drafts(), { calls: { 'github::pending': slow } })
      // A phone has nothing of the list yet; a wide page has the steps, without a count.
      if (tag === 'repos') expect(host.findAll('step-all')).toEqual([])
      else expect(steps()).toEqual(['All', 'Fix', 'Answer', 'Review', 'Merge', 'Drafts'])
      expect(read(host).join()).not.toMatch(/Nothing/)
      ends()
      await host.settle()
      expect(steps()[0]).toBe('All 11')
    })

    it('counts each step, and shows only what waits for the one that is picked', async () => {
      await open()
      expect(steps()).toEqual(['All 11', 'Fix 1', 'Answer 3', 'Review 2', 'Merge 0', 'Drafts 4'])
      await press('step-drafts')
      expect(keys()).toEqual([
        'acme/shop',
        'acme/shop#491',
        'acme/mailer',
        'acme/mailer#99',
        'acme/billing',
        'acme/billing#214',
        'acme/billing#215',
      ])
      await press('step-fix')
      expect(keys()).toEqual(['acme/shop', 'acme/shop#482'])
      expect(rows()[0].many).toBe('1')
      await press('step-merge')
      expect(rows()).toEqual([])
      expect(read(host, 'empty')).toEqual(['Nothing waits for that', 'All has the others.'])
      await press('step-all')
      expect(keys()).toContain('acme/docs')
    })

    it('looks for words among them too', async () => {
      await open()
      await press('step-drafts')
      await press('find')
      await host.type('query', 'receipt')
      expect(keys()).toEqual(['acme/billing', 'acme/billing#214'])
      // Two have the word: the other is an issue.
      expect(steps()).toEqual(['All 2', 'Fix 0', 'Answer 0', 'Review 0', 'Merge 0', 'Drafts 1'])
      await press('find')
      expect(keys()).toHaveLength(7)
    })

    it('folds a repository, on this device, and opens it from the end of its row', async () => {
      await open()
      await host.itemPress(tag, 'acme/shop')
      expect(keys().slice(0, 2)).toEqual(['acme/shop', 'acme/mailer'])
      expect(rows()[0]).toMatchObject({ open: false, many: '4' })
      expect(host.storage.get('settings')).toMatchObject({ folded: ['acme/shop'] })
      const { storage } = host
      host.dispose()
      await open(drafts(), { storage: Object.fromEntries(storage) })
      expect(keys()).not.toContain('acme/shop#491')
      // What somebody looks for shows all the same.
      await press('find')
      await host.type('query', 'address form keeps')
      expect(keys()).toEqual(['acme/shop', 'acme/shop#491'])
      await press('find')
      await host.itemPress(tag, 'acme/shop')
      expect(keys()).toContain('acme/shop#491')
      expect(host.storage.get('settings')).toMatchObject({ folded: [] })
    })

    it('one that goes takes its place in the counts with it', async () => {
      const w = drafts()
      await open(w)
      leave(w, 491)
      await host.tick(120_000)
      await host.settle()
      expect(steps()[5]).toBe('Drafts 3')
      expect(shown(host, 'go-through')).toBe(true)
    })
  })
}
