/** What waits, by repository (G11 A), on a phone. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import {
  app,
  called,
  deck,
  type Json,
  MINUTE,
  NOW,
  pressed,
  read,
  SECOND,
  shown,
  WIDE,
  type World,
  world,
} from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function repos(w: World = world(), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount('root')
  await host.settle()
  return host
}
const rows = () => host.items('repos') as Json[]
const lines = (tag = 'repos') =>
  (host.items(tag) as Json[]).map((r) =>
    r.kind === 1 ? `  ${r.title} | ${r.detail}` : `${r.title} | ${r.kind ? 'nothing waits' : r.many}`,
  )
const row = (n: number) => rows().findIndex((r) => String(r.key).endsWith(`#${n}`))
const touch = async (n: number) => {
  await host.itemPress('repos', rows()[row(n)].key)
  await host.settle()
}

describe('what waits', () => {
  it('stands under its repository, and the quiet ones come last', async () => {
    await repos()
    expect(lines()).toEqual([
      'acme/shop | 3',
      '  Retry warehouse-api with backoff | Mira approved, 1 of 5 checks failed',
      '  Checkout shows an error page when the warehouse is slow | Yours, #482 closes it',
      '  Split the address form | Mira wants your review, 12 files',
      'acme/mailer | 2',
      '  Keep at most 4 SMTP connections | Leo asks a question on line 31',
      '  SMTP 421 too many connections | Mira asks: is #96 for this?',
      'acme/billing | 2',
      '  Invoice footer for 2027 | Leo wants your review, 2 lines',
      '  Refund receipt shows the gross total | Yours, no pull request yet',
      'acme/docs | nothing waits',
    ])
    expect(host.prop('hero', 'text')).toBe('7 wait for you')
    expect(host.prop('hero-under', 'text')).toBe('in 3 repositories')
  })

  it('a check that failed is on top, runs again from there, and says how it ended', async () => {
    const w = world()
    await repos(w)
    expect(read(host, 'failing')).toEqual(['e2e phone failed on #482', 'Run again'])
    await pressed(host, 'run-again')
    expect(called(host, 'github::run::rerun')).toEqual([{ repo: 'acme/shop', run_id: 482001, failed: true }])
    expect(read(host, 'again')[0]).toBe('e2e phone runs again on #482')

    const item = w.day['github::item {"number":482,"repo":"acme/shop"}']
    const at = (ms: number) => new Date(NOW + ms).toISOString()
    item.read_at = at(25 * SECOND)
    item.card.pr.checks = { ...item.card.pr.checks, failed: 0, running: 1, broken: [] }
    await host.tick(25 * SECOND)
    expect(read(host, 'again')[0]).toBe('e2e phone runs again on #482')

    item.read_at = at(4 * MINUTE)
    item.card.pr.checks = { ...item.card.pr.checks, running: 0, passed: 5 }
    await host.tick(30 * SECOND)
    expect(read(host, 'again')).toEqual(['#482 passed its 5 checks', 'Open'])
    await pressed(host, 'again-open')
    expect(deck(host)[1]).toEqual(['item', { repo: 'acme/shop', number: 482 }])
  })

  it('a run that could not start leaves it as it was, and says why', async () => {
    const w = world({ broken: { 'github::run::rerun': new HostError('forbidden', 'Must have admin rights') } })
    await repos(w)
    await pressed(host, 'run-again')
    expect(shown(host, 'again')).toBe(false)
    expect(shown(host, 'failing')).toBe(true)
    expect(host.toasts[0].text).toContain('GitHub did not allow it. Must have admin rights')
  })

  it('what needs a word opens over the list, and the rest opens its page', async () => {
    await repos()
    await touch(482)
    expect(deck(host)[1]).toEqual(['item', { repo: 'acme/shop', number: 482 }])
    await host.back()
    await touch(96)
    expect(read(host, 'peek')).toEqual(
      expect.arrayContaining([
        'acme/mailer #96',
        'Yours. Leo asks a question on line 31. The 4 checks passed.',
        'Send',
      ]),
    )
    expect(host.prop('peek-do', 'enabled')).toBe(false)
    await host.type('peek-answer', '4 for all of them.')
    await pressed(host, 'peek-do')
    expect(called(host, 'github::pr::reply')).toEqual([
      { repo: 'acme/mailer', number: 96, comment_id: 9011, body: '4 for all of them.' },
    ])
    expect(host.toasts.at(-1)?.text).toBe('You answered on #96')
    expect(host.prop('peek', 'open')).toBe(false)
  })

  it('a review asked for is approved for the commit that was read', async () => {
    await repos()
    await touch(212)
    await pressed(host, 'peek-do')
    const [review] = called(host, 'github::pr::review')
    expect(review).toMatchObject({ repo: 'acme/billing', number: 212, event: 'approve' })
    expect(review.commit_sha).toMatch(/^[0-9a-f]{40}$/)
  })

  it('the search looks in titles, numbers and people', async () => {
    await repos()
    await pressed(host, 'find')
    await host.type('query', 'smtp')
    expect(lines()).toEqual([
      'acme/mailer | 2',
      '  Keep at most 4 SMTP connections | Leo asks a question on line 31',
      '  SMTP 421 too many connections | Mira asks: is #96 for this?',
    ])
    await host.type('query', '#212')
    expect(rows()).toHaveLength(2)
    await host.type('query', 'zebra')
    expect(rows()).toHaveLength(0)
    expect(read(host, 'empty')[0]).toBe('Nothing with that')
  })
})

describe('the older pages', () => {
  const PENDING = 'github::pending'
  const [W1, W2, W3] = ['2026-11-18T00:00:00Z', '2026-10-01T00:00:00Z', '2026-09-01T00:00:00Z']
  /** Another page, after `before`: these numbers in acme/shop, or nothing that waits. */
  function older(w: World, before: string, numbers: number[], next: string | null, left = 0) {
    const first = w.day[`${PENDING} {}`]
    const shop = first.repos.find((r: Json) => r.repo === 'acme/shop')
    const items = numbers.map((number, i) => ({
      ...JSON.parse(JSON.stringify(shop.items[0])),
      number,
      title: `Old ${number}`,
      updated_at: new Date(Date.parse(before) - (i + 1) * MINUTE).toISOString(),
    }))
    w.day[`${PENDING} {"before":"${before}"}`] = {
      ...first,
      next,
      left_out: left,
      repos: items.length ? [{ ...shop, items }] : [],
      order: numbers.map((number) => ({ repo: 'acme/shop', number })),
    }
  }
  const paged = (): World => {
    const w = world()
    Object.assign(w.day[`${PENDING} {}`], { next: W1, left_out: 5 })
    return w
  }
  const more = async () => {
    await host.press('load-more')
    await host.settle()
  }
  const asked = () => called(host, PENDING).map((p) => p.before ?? null)
  const has = (n: number) => row(n) >= 0

  it('come one at a time, under what is there, until there are no more', async () => {
    const w = paged()
    older(w, W1, [40, 41], W2, 3)
    older(w, W2, [30], null)
    await repos(w)
    expect(read(host, 'left-out')).toEqual(['5 older open on GitHub'])
    expect(asked()).toEqual([null])
    const before = rows().length
    await more()
    expect(asked()).toEqual([null, W1])
    expect(rows()).toHaveLength(before + 2)
    expect(read(host, 'left-out')).toEqual(['3 older open on GitHub'])
    await more()
    expect(asked()).toEqual([null, W1, W2])
    expect(has(30)).toBe(true)
    expect(shown(host, 'load-more')).toBe(false)
  })

  it('one where nothing waits is passed over', async () => {
    const w = paged()
    older(w, W1, [], W2, 3)
    older(w, W2, [30], W3, 2)
    await repos(w)
    await more()
    expect(asked()).toEqual([null, W1, W2])
    expect(has(30)).toBe(true)
    expect(host.prop('load-more', 'enabled')).toBe(true)
  })

  it('one that GitHub does not give says so, and is asked for again', async () => {
    const w = paged()
    older(w, W1, [40], null)
    await repos(w)
    w.broken[PENDING] = new HostError('github_error', 'gh: HTTP 502')
    await more()
    expect(read(host, 'more-failed')).toEqual(['GitHub did not answer in time'])
    expect(has(482)).toBe(true)
    delete w.broken[PENDING]
    await more()
    expect(has(40)).toBe(true)
    expect(shown(host, 'more-failed')).toBe(false)
  })

  it('one that is asked for again is on its way, and is not asked for twice', async () => {
    const w = paged()
    older(w, W1, [40], null)
    let give = () => {}
    let held: Promise<void> | null = null
    let down = true
    const calls = {
      [PENDING]: async (p: Json) => {
        if (p.before) {
          await held
          if (down) throw new HostError('github_error', 'gh: HTTP 502')
        }
        return JSON.parse(JSON.stringify(w.day[`${PENDING} ${p.before ? `{"before":"${p.before}"}` : '{}'}`]))
      },
    }
    await repos(w, { calls } as Parameters<typeof app>[1])
    await more()
    expect(shown(host, 'more-failed')).toBe(true)
    held = new Promise<void>((go) => {
      give = go
    })
    down = false
    const was = asked().length
    await more()
    expect(host.prop('load-more', 'loading')).toBe(true)
    expect(host.prop('load-more', 'enabled')).toBe(false)
    expect(shown(host, 'more-failed')).toBe(false)
    expect(asked()).toHaveLength(was + 1)
    give()
    await host.settle()
    expect(has(40)).toBe(true)
  })

  it('stay while they are read again, when the first page ends elsewhere', async () => {
    const w = paged()
    older(w, W1, [40, 41], null)
    let held: Promise<void> | null = null
    const calls = {
      [PENDING]: async (p: Json) => {
        if (p.before) await held
        return JSON.parse(JSON.stringify(w.day[`${PENDING} ${p.before ? `{"before":"${p.before}"}` : '{}'}`]))
      },
    }
    await repos(w, { calls } as Parameters<typeof app>[1])
    await more()
    // One more on the first page: it ends later now, and one of its own went.
    const moved = '2026-11-18T00:05:00Z'
    const first = w.day[`${PENDING} {}`]
    first.next = moved
    for (const r of first.repos) r.items = r.items.filter((c: Json) => c.number !== 482)
    older(w, moved, [39, 40, 41], null)
    let give = () => {}
    held = new Promise<void>((go) => {
      give = go
    })
    // Past the time a reading may take: it failed, and what was there stays.
    await host.tick(3 * MINUTE)
    await host.settle()
    expect(asked().at(-1)).toBe(moved)
    expect(shown(host, 'more-failed')).toBe(true)
    expect([has(39), has(40), has(41), has(482)]).toEqual([false, true, true, false])
    give()
    held = null
    await host.press('load-more')
    await host.settle()
    expect([has(39), has(40), has(41), has(482)]).toEqual([true, true, true, false])
  })

  it('the wide page counts them, and has them under the ones of its repository', async () => {
    const w = paged()
    older(w, W1, [40], null)
    await repos(w, WIDE)
    expect(host.prop('step-all', 'text')).toBe('All 7+')
    await more()
    expect(host.prop('step-all', 'text')).toBe('All 8')
    // In the section that was there, under its own.
    const keys = (host.items('desk-list') as Json[]).map((r) => r.key)
    expect(keys.slice(0, 6)).toEqual([
      'acme/shop',
      'acme/shop#482',
      'acme/shop#478',
      'acme/shop#477',
      'acme/shop#40',
      'acme/mailer',
    ])
  })
})

describe('the reading', () => {
  it('is asked for once, again at the pace the worker sets, and not while nobody looks', async () => {
    await repos()
    expect(called(host, 'github::pending')).toEqual([{}])
    await host.tick(2 * MINUTE)
    expect(called(host, 'github::pending')).toHaveLength(2)
    await host.env({ visible: false })
    await host.tick(10 * MINUTE)
    expect(called(host, 'github::pending')).toHaveLength(2)
    await host.env({ visible: true })
    expect(called(host, 'github::pending')).toHaveLength(3)
  })

  /** An agent that calls `gh` every 15 s, for `minutes`. */
  const agent = async (minutes: number, event: Json) => {
    for (let i = 0; i < minutes * 4; i++) {
      await host.emitObserved('github::on-called', { function_id: 'github::exec', repo: null, ok: true, ...event })
      await host.tick(15 * SECOND)
    }
  }
  it('is not asked for again by what only reads, and by what others write once a minute at most', async () => {
    await repos()
    await agent(60, { wrote: false, repo: 'acme/shop' })
    // Its own pace, two minutes.
    expect(called(host, 'github::pending')).toHaveLength(31)
    host.dispose()
    await repos()
    await agent(60, { wrote: true, repo: 'acme/shop' })
    expect(called(host, 'github::pending').length).toBeGreaterThan(50)
    expect(called(host, 'github::pending').length).toBeLessThanOrEqual(61)
    host.dispose()
    // One that failed may have written all the same.
    await repos()
    await agent(5, { wrote: true, repo: 'acme/shop', ok: false })
    expect(called(host, 'github::pending')).toHaveLength(6)
  })

  it('keeps the worker’s pace when the hour’s points run low, whatever others write', async () => {
    const w = world()
    for (const answer of Object.values(w.day) as Json[]) if (answer.refresh_ms) answer.refresh_ms = 10 * MINUTE
    host = await app(w, WIDE)
    await host.mount('root')
    await host.settle()
    await host.press('step-open')
    await host.settle()
    const lists = () => called(host, 'github::pending').length + called(host, 'github::repo::overview').length
    const before = lists()
    await agent(60, { wrote: true })
    // Five lists on screen, six times an hour each.
    expect(lists() - before).toBeLessThanOrEqual(5 * 6)
  })

  it('says how old it is when GitHub gives no new one', async () => {
    const w = world()
    w.day['github::pending {}'].late = { code: 'rate_limited', message: 'API rate limit exceeded' }
    await repos(w)
    expect(read(host, 'late')).toEqual(['GitHub asks to wait. This is what was here before.'])
    expect(rows()).toHaveLength(11)
  })

  it('says what to do when nobody is signed in', async () => {
    await repos(world({ broken: { 'github::pending': new HostError('not_signed_in', 'gh auth login') } }))
    expect(read(host, 'error')[0]).toBe('GitHub is not signed in here')
    expect(read(host, 'error')[1]).toContain('gh auth login')
  })

  it('nothing waits', async () => {
    const w = world()
    const p = w.day['github::pending {}']
    for (const r of p.repos) r.items = []
    p.order = []
    await repos(w)
    expect(read(host, 'hero')).toEqual(['Nothing waits for you'])
    expect(shown(host, 'go-through')).toBe(false)
    expect(shown(host, 'failing')).toBe(false)
  })
})

describe('the repositories on the page', () => {
  const pick = (label: string) => ({
    ui: { actionMenu: (m: unknown) => (m as Json).actions.findIndex((a: Json) => a.label === label) },
  })
  it('are chosen from the ones the person works in, or by name, and kept on the device', async () => {
    const w = world()
    w.day['github::pending {"repos":["acme/shop","acme/billing","acme/docs","acme/tools"]}'] =
      w.day['github::pending {}']
    await repos(w, pick('Choose repositories'))
    await pressed(host, 'more')
    expect(read(host, 'choose')).toEqual(expect.arrayContaining(['acme/shop', '6 pull requests · 12 issues']))
    await host.toggle('follow-acme/mailer')
    await host.type('repo-name', 'acme/tools')
    await pressed(host, 'add-repo')
    await pressed(host, 'chosen')
    expect(host.storage.get('settings')).toEqual({
      repos: ['acme/shop', 'acme/billing', 'acme/docs', 'acme/tools'],
      quiet: false,
      folded: [],
    })
    expect(called(host, 'github::pending').at(-1)).toEqual({
      repos: ['acme/shop', 'acme/billing', 'acme/docs', 'acme/tools'],
    })
  })
  it('a name the worker refuses is not offered: one of them would stop the whole page', async () => {
    const host = await repos(world(), pick('Choose repositories'))
    await pressed(host, 'more')
    for (const name of [
      'acme',
      'acme/..',
      './tools',
      '-R/tools',
      'acme/-x',
      'ghe.example.com/acme/tools',
      'acme/to ols',
    ]) {
      await host.type('repo-name', name)
      expect(shown(host, 'add-repo'), name).toBe(false)
    }
    for (const name of ['acme/.github', 'a-b/c.d_e']) {
      await host.type('repo-name', name)
      expect(shown(host, 'add-repo'), name).toBe(true)
    }
  })
  it('the quiet ones can be hidden', async () => {
    await repos(world(), pick('Hide quiet ones'))
    await pressed(host, 'more')
    expect(rows().map((r) => r.key)).not.toContain('acme/docs')
  })
})
