/** What waits, by repository (G11 A), on a phone. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, deck, type Json, MINUTE, NOW, read, SECOND, shown, type World, world } from './fake'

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
const lines = () => rows().map((r) => (r.kind ? `  ${r.title} | ${r.detail}` : `${r.title} | ${r.detail} | ${r.many}`))
const row = (n: number) => rows().findIndex((r) => String(r.key).endsWith(`#${n}`))
const touch = async (n: number) => {
  await host.itemPress('repos', rows()[row(n)].key)
  await host.settle()
}

describe('what waits', () => {
  it('stands under its repository, and the quiet ones come last', async () => {
    await repos()
    expect(lines()).toEqual([
      'acme/shop | 6 pull requests · 12 issues | 3',
      '  Retry warehouse-api with backoff | Mira approved, 1 check failed',
      '  Split the address form | Mira wants your review, 12 files',
      '  Checkout shows an error page when the warehouse is slow | Yours, #482 closes it',
      'acme/mailer | 2 pull requests · 4 issues | 2',
      '  Keep at most 4 SMTP connections | Leo asks a question on line 31',
      '  SMTP 421 too many connections | Mira asks: is #96 for this?',
      'acme/billing | 3 pull requests · 5 issues | 2',
      '  Invoice footer for 2027 | Leo wants your review, 2 lines',
      '  Refund receipt shows the gross total | Yours, no pull request yet',
      'acme/docs | 1 pull request · 3 issues | ',
    ])
    expect(read(host).slice(0, 2)).toEqual(['GitHub', 'acme · 4 repositories'])
    expect(host.prop('hero', 'text')).toBe('7 wait for you')
  })

  it('a check that failed is on top, runs again from there, and says how it ended', async () => {
    const w = world()
    await repos(w)
    expect(read(host, 'failing')).toEqual(['e2e phone failed on #482', 'Run again'])
    await host.press('run-again')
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
    await host.press('again-open')
    expect(deck(host)[1]).toEqual(['item', { repo: 'acme/shop', number: 482 }])
  })

  it('a run that could not start leaves it as it was, and says why', async () => {
    const w = world({ broken: { 'github::run::rerun': new HostError('forbidden', 'Must have admin rights') } })
    await repos(w)
    await host.press('run-again')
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
    await host.press('peek-do')
    expect(called(host, 'github::pr::reply')).toEqual([
      { repo: 'acme/mailer', number: 96, comment_id: 9011, body: '4 for all of them.' },
    ])
    expect(host.toasts.at(-1)?.text).toBe('You answered on #96')
    expect(host.prop('peek', 'open')).toBe(false)
  })

  it('a review asked for is approved for the commit that was read', async () => {
    await repos()
    await touch(212)
    await host.press('peek-do')
    const [review] = called(host, 'github::pr::review')
    expect(review).toMatchObject({ repo: 'acme/billing', number: 212, event: 'approve' })
    expect(review.commit_sha).toMatch(/^[0-9a-f]{40}$/)
  })

  it('the search looks in titles, numbers and people', async () => {
    await repos()
    await host.press('find')
    await host.type('query', 'smtp')
    expect(lines()).toEqual([
      'acme/mailer | 2 pull requests · 4 issues | 2',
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

  it('comes again after a write by anybody, once for several', async () => {
    await repos()
    for (const fn of ['github::pr::review', 'github::pr::merge', 'github::pr::list']) {
      await host.emitObserved('github::on-called', { function_id: fn, repo: 'acme/shop', ok: true })
    }
    await host.tick(400)
    expect(called(host, 'github::pending')).toHaveLength(2)
    await host.emitObserved('github::on-called', { function_id: 'github::pr::list', repo: 'acme/shop', ok: true })
    await host.tick(400)
    expect(called(host, 'github::pending')).toHaveLength(2)
    // One that failed may have written all the same: looked at, once in a while.
    for (let i = 0; i < 3; i++) {
      await host.emitObserved('github::on-called', { function_id: 'github::pr::merge', repo: 'acme/shop', ok: false })
      await host.tick(400)
    }
    expect(called(host, 'github::pending')).toHaveLength(3)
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
    await host.press('more')
    expect(read(host, 'choose')).toEqual(expect.arrayContaining(['acme/shop', '6 pull requests · 12 issues']))
    await host.toggle('follow-acme/mailer')
    await host.type('repo-name', 'acme/tools')
    await host.press('add-repo')
    await host.press('chosen')
    expect(host.storage.get('settings')).toEqual({
      repos: ['acme/shop', 'acme/billing', 'acme/docs', 'acme/tools'],
      quiet: false,
    })
    expect(called(host, 'github::pending').at(-1)).toEqual({
      repos: ['acme/shop', 'acme/billing', 'acme/docs', 'acme/tools'],
    })
  })
  it('the quiet ones can be hidden', async () => {
    await repos(world(), pick('Hide quiet ones'))
    await host.press('more')
    expect(rows().map((r) => r.key)).not.toContain('acme/docs')
  })
})
