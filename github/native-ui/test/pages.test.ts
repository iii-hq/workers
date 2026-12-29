/** The other pages: a repository, an artifact and its pictures, a file and the review, what waits one at a time. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, deck, type Json, pressed, read, shown, WIDE, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function page(name: string, params: Json = {}, w: World = world(), options: Json = {}) {
  host = await app(w, options)
  await host.mount(name, params)
  await host.settle()
  return host
}
const press = (tag: string) => pressed(host, tag)
const keys = async (k: string) => {
  await host.shortcut(k)
  await host.settle()
}
const SHOP = { repo: 'acme/shop' }
const PULL = { repo: 'acme/shop', number: 482 }
const SHOT = 'https://github.com/user-attachments/assets/'
const undo = { ui: { toast: (t: unknown) => (t as Json).action === 'Undo' } }

describe('a repository', () => {
  const titles = () => (host.items('things') as Json[]).map((r) => r.detail.split(' · ')[0])
  it('shows its pull requests and its issues, by filter, label and release', async () => {
    await page('repo', SHOP)
    expect(titles()).toHaveLength(6)
    await press('filter-Failing')
    expect(titles()).toEqual(['#482'])
    await press('filter-Failing')
    expect(read(host, 'release')).toEqual(['Release 2.4, 18 Dec', '11 of 14 in', 'Left: #482, #481 and #470'])
    await press('release')
    expect([...titles()].sort()).toEqual(['#470', '#481', '#482'])
    await press('release')
    await host.select('kind', 1)
    await press('label-bug')
    expect(titles()).toContain('#478')
    expect((host.items('things') as Json[]).every((r) => /bug/.test(r.detail))).toBe(true)
  })

  it('asks GitHub for what is closed', async () => {
    await page('repo', SHOP)
    await press('closed')
    expect(called(host, 'github::repo::overview')).toEqual([SHOP, { ...SHOP, closed: true }])
    expect(shown(host, 'release')).toBe(false)
    await press('closed')
    expect(titles()).toHaveLength(6)
  })

  it('looks here first, and on GitHub only for what is not all here, once the person stops writing', async () => {
    const w = world()
    await page('repo', SHOP, w)
    await host.type('search', 'address')
    await host.tick(700)
    const { prs, prs_total } = w.day['github::repo::overview {"repo":"acme/shop"}']
    const asks = called(host, 'github::repo::overview').filter((p) => p.search)
    expect(asks).toEqual(prs_total > prs.length ? [{ ...SHOP, search: 'address' }] : [])
    expect(titles()).toContain('#477')
  })

  it('opens an issue with its labels, and goes to it', async () => {
    const w = world({ output: { 'github::issue::create': 'https://github.com/acme/shop/issues/490\n' } })
    await page('repo', SHOP, w, { ui: { toast: (t: unknown) => (t as Json).action === 'Open' } })
    await press('new-issue')
    expect(host.prop('create-issue', 'enabled')).toBe(false)
    await host.type('issue-title', 'The cart forgets a gift note')
    await press('put-bug')
    await host.toggle('issue-mine')
    await press('create-issue')
    expect(called(host, 'github::issue::create')).toEqual([
      { ...SHOP, title: 'The cart forgets a gift note', body: '', labels: ['bug'], assignees: ['@me'] },
    ])
    expect(deck(host).at(-1)).toEqual(['item', { ...SHOP, number: 490 }])
  })
})

describe('an artifact', () => {
  it('is drawn with its pictures, and spoken about by its name and version', async () => {
    await page('artifact', { ...PULL, artifact: 1 })
    expect(read(host).slice(0, 2)).toEqual(['Checkout with a slow warehouse', 'Artifact 1 of #482, by acme-agent'])
    expect(read(host, 'behind')).toEqual(['newest commit'])
    await host.type('about', 'The lamp is cut.')
    await press('about-send')
    expect(called(host, 'github::pr::comment')).toEqual([
      {
        ...PULL,
        body: 'About [Checkout with a slow warehouse](https://github.com/acme/shop/pull/482/artifacts/1), version 3:\n\nThe lamp is cut.',
      },
    ])
  })

  it('goes back to an older version, which says what it was made for', async () => {
    await page('artifact', { ...PULL, artifact: 1 })
    await host.slide('versions', 1)
    await host.settle()
    expect(called(host, 'github::pr::artifact').at(-1)).toMatchObject({ artifact: 1, version: 1 })
    expect(read(host, 'older')).toEqual([
      'This is version 1 of 3',
      'Made for 41d0e7c: Wait longer before each try',
      'Newest',
    ])
    await press('newest')
    expect(shown(host, 'older')).toBe(false)
  })

  it('a report is a page of the worker, never kept on the device', async () => {
    await page('artifact', { ...PULL, artifact: 2 })
    const src = host.prop('report', 'src') as Json
    expect(src.fn).toBe('github::pr::artifact-media')
    expect(src.payload).toMatchObject({ ...PULL, artifact: 2 })
    expect(src.key).toBeUndefined()
  })

  it('a link in one opens a page here, or asks for the browser, and a script does nothing', async () => {
    const w = world()
    w.day['github::pr::artifact {"artifact":3,"number":482,"repo":"acme/shop"}'].body =
      'See #478, [this](https://acme.example/a) and [that](javascript:alert(1)).'
    await page('artifact', { ...PULL, artifact: 3 }, w)
    const words = host.findAll({ type: 'Markdown' })[0]
    await host.link(words.id, 'https://acme.example/a')
    expect(host.opened).toEqual(['https://acme.example/a'])
    await host.link(words.id, 'javascript:alert(1)')
    expect(host.opened).toHaveLength(1)
    await host.link(words.id, 'ref:#478')
    await host.settle()
    expect(deck(host).at(-1)).toEqual(['item', { ...SHOP, number: 478 }])
  })

  it('its pictures go one by one, with the one before in the same place', async () => {
    await page('picture', { ...PULL, artifact: 1, url: `${SHOT}2d7b9c74-1b3e-4f20-8c55-73c3b2e5f303` })
    expect(host.prop('caption', 'text')).toBe('It came back on the fourth try')
    expect(shown(host, 'side')).toBe(false)
    await host.select('track', 0)
    await host.settle()
    expect(host.prop('caption', 'text')).toBe('The address stays, and the button stays on')
    await host.select('side', 0)
    expect(host.prop('caption', 'text')).toBe('Before: A blank page: the cart and the address were gone')
    await press('closer')
    expect(host.prop('near', 'zoom')).toBe(true)
  })

  it('the picture stays in its place when a foldable opens and closes', async () => {
    await page('picture', { ...PULL, artifact: 1, url: `${SHOT}2d7b9c74-1b3e-4f20-8c55-73c3b2e5f303` })
    await host.select('track', 0)
    await host.settle()
    for (const width of [884, 411]) {
      const before = host.find('track').id
      await host.env({ width })
      await host.settle()
      // A track of its own for each width: an app doesn't move one whose slides became wider.
      expect(host.find('track').id).not.toBe(before)
      expect(host.prop('track', 'at')).toBe(0)
      expect(host.prop('caption', 'text')).toBe('The address stays, and the button stays on')
    }
  })

  it('is one touch from the pull request on a wide page, at the picture touched, and so are the others', async () => {
    await page('root', {}, world(), WIDE)
    expect(read(host, 'strip')).toContain('by acme-agent, for the newest commit')
    expect(read(host, 'made-2')).toContain('1 commit behind')
    await host.press('made-3')
    await host.settle()
    expect(called(host, 'github::pr::artifact').at(-1)).toMatchObject({ artifact: 3 })
    await page('artifact', { ...PULL, artifact: 1, url: `${SHOT}2d7b9c74-1b3e-4f20-8c55-73c3b2e5f303` }, world(), WIDE)
    expect(host.prop('frame-1', 'selected')).toBe(true)
  })
  it('on a wide screen the list, the pictures and what was said are side by side', async () => {
    await page('artifact', { ...PULL, artifact: 1 }, world(), WIDE)
    expect(shown(host, 'artifacts')).toBe(true)
    expect(read(host, 'caption')).toEqual(['The address stays, and the button stays on'])
    await press('frame-1')
    expect(read(host, 'caption')).toEqual(['It came back on the fourth try'])
    await press('pick-3')
    expect(called(host, 'github::pr::artifact').at(-1)).toMatchObject({ artifact: 3 })
    await press('approve')
    expect(called(host, 'github::pr::review')[0]).toMatchObject({ ...PULL, event: 'approve' })
  })
})

describe('a file', () => {
  const SYNC = 'inventory/src/sync.ts'
  const at = { ...PULL, path: SYNC }
  it('has the file’s own numbers beside its lines, cut where somebody spoke', async () => {
    await page('file', at)
    expect(host.prop('lines-0', 'numbers')).toEqual([null, 1, 2, 3, null, 39, 39, 40, 41, 42, 43, 42, 44, 45, 46])
    expect(host.prop('lines-15', 'numbers')).toEqual([47, 44, 48, 49])
    expect(read(host, 'thread-9008').slice(0, 2)).toEqual(['Resolved', 'Mira'])
  })

  it('a touch on a line writes about it, there at once', async () => {
    await page('file', at)
    await host.select('lines-15', 2)
    await host.settle()
    expect(host.prop('line', 'placeholder')).toBe('Comment on line 44')
    await host.type('line', 'Why not keep the words?')
    await press('line-send')
    const [sent] = called(host, 'github::pr::review')
    expect(sent).toMatchObject({
      ...PULL,
      event: 'comment',
      comments: [{ path: SYNC, line: 44, side: 'LEFT', body: 'Why not keep the words?' }],
    })
    expect(sent.commit_sha).toMatch(/^[0-9a-f]{40}$/)
    expect(shown(host, 'line')).toBe(false)
  })

  it('a hunk’s title is not a line, and without a right to answer no line is', async () => {
    await page('file', at)
    await host.select('lines-0', 5)
    expect(shown(host, 'line')).toBe(false)
    host.dispose()
    const w = world()
    w.day['github::item {"number":482,"repo":"acme/shop"}'].can.review = false
    await page('file', at, w)
    await host.select('lines-0', 7)
    expect(shown(host, 'line')).toBe(false)
  })

  it('is marked as read, and the mark goes when GitHub says no', async () => {
    await page('file', at)
    await press('read')
    expect(called(host, 'github::pr::viewed')).toEqual([{ ...PULL, path: SYNC, viewed: true }])
    host.dispose()
    await page('file', at, world({ broken: { 'github::pr::viewed': new HostError('forbidden', 'no') } }))
    await press('read')
    expect(host.prop('read', 'active')).toBeFalsy()
  })

  it('on a wide screen what is written waits, and goes in one review with the answer', async () => {
    await page('file', at, world(), { ...WIDE, ...undo })
    await host.select('lines-15', 3)
    await host.settle()
    await host.type('line', 'Better.')
    await press('line-send')
    expect(called(host, 'github::pr::review')).toEqual([])
    expect(read(host, 'review')).toEqual(expect.arrayContaining(['1 to send', 'sync.ts, line 48', 'Better.']))
    await host.type('note', 'All good.')
    await press('review-yes')
    expect(called(host, 'github::pr::review')).toEqual([
      expect.objectContaining({
        ...PULL,
        event: 'approve',
        body: 'All good.',
        comments: [{ path: SYNC, line: 48, side: 'RIGHT', body: 'Better.' }],
      }),
    ])
    expect(shown(host, 'drop-draft')).toBe(false)
  })

  it('goes by the keys on a wide screen, and one letter approves only after a question', async () => {
    const asked: Json[] = []
    await page('file', at, world(), { ...WIDE, ui: { confirm: (d: unknown) => asked.push(d as Json) > 1 } })
    await keys('j')
    expect(host.prop(`file-inventory/test/sync.spec.ts`, 'selected')).toBe(true)
    await keys('k')
    await keys('v')
    expect(called(host, 'github::pr::viewed')).toEqual([{ ...PULL, path: SYNC, viewed: true }])
    await keys('a')
    expect(asked[0].title).toBe('Approve acme/shop#482?')
    expect(called(host, 'github::pr::review')).toEqual([])
    await keys('a')
    expect(called(host, 'github::pr::review')).toHaveLength(1)
  })
})

describe('the desk of a wide screen', () => {
  const on = () => (host.items('desk-list') as Json[]).find((r) => r.on)?.key
  it('has the first that waits beside the list, and goes through them by the keys', async () => {
    await page('root', {}, world(), WIDE)
    expect(on()).toBe('acme/shop#482')
    expect(read(host, 'title')).toEqual(['Retry warehouse-api with backoff'])
    await keys('j')
    expect(on()).toBe('acme/shop#478')
    await keys('k')
    await keys('k')
    expect(on()).toBe('acme/shop#482')
    await keys('m')
    expect(host.prop('merge-sheet', 'open')).toBe(true)
    expect(called(host, 'github::pr::merge')).toEqual([])
  })

  it('is by repository, the last updated first in each, and says how many wait over it', async () => {
    await page('root', {}, world(), WIDE)
    const rows = host.items('desk-list') as Json[]
    expect(rows.filter((r) => r.kind === 0).map((r) => r.key)).toEqual(['acme/shop', 'acme/mailer', 'acme/billing'])
    const times = rows.slice(1, 4).map((r) => r.at)
    expect(times).toEqual([...times].sort((a, b) => b - a))
    expect(read(host).slice(0, 2)).toEqual(['7 wait for you', 'in 3 repositories'])
    expect(shown(host, 'load-more')).toBe(false)
  })

  it('approves from a key only after a question', async () => {
    await page('root', {}, world(), WIDE)
    await keys('a')
    expect(host.dialogs).toHaveLength(1)
    expect(called(host, 'github::pr::review')).toEqual([])
  })

  it('shows everything open, a reading for each repository', async () => {
    await page('root', {}, world(), WIDE)
    expect(called(host, 'github::repo::overview')).toEqual([])
    await host.press('step-open')
    await host.settle()
    expect(
      called(host, 'github::repo::overview')
        .map((p) => p.repo)
        .sort(),
    ).toEqual(['acme/billing', 'acme/docs', 'acme/mailer', 'acme/shop'])
    expect((host.items('desk-list') as Json[]).map((r) => r.key)).toContain('acme/shop#481')
  })

  it('an issue has who, when and the ways to close it at its side', async () => {
    await page('root', {}, world(), WIDE)
    await host.itemPress('desk-list', 'acme/shop#478')
    await host.settle()
    expect(read(host, 'side')).toEqual(expect.arrayContaining(['Open', 'Close it', 'You have it']))
    expect(shown(host, 'merge')).toBe(false)
  })

  it('a narrower window has the answers under the text', async () => {
    await page('root', {}, world(), { env: { windowClass: 'wide', width: 940, height: 800 } })
    expect(shown(host, 'side')).toBe(false)
    expect(shown(host, 'tabs')).toBe(true)
    await press('merge')
    expect(host.prop('merge-sheet', 'open')).toBe(true)
  })
})

describe('what waits, one at a time', () => {
  it('has first what frees the most, and one left for later comes last', async () => {
    await page('next')
    expect(read(host, 'now-482')).toEqual([
      'Now',
      'acme/shop #482',
      'Retry warehouse-api with backoff',
      'Mira approved. 1 of 5 checks failed. Nothing else is missing.',
      'e2e phone failed',
      '9:50',
      'The banner was still there after 30 s: the warehouse answered 504 five times.',
      '2.4 waits for this, #481 and #470. The freeze starts at 16:00.',
      'Later',
      'Open',
      'Run again',
    ])
    await press('later')
    expect(shown(host, 'now-96')).toBe(true)
    expect(host.findAll('then-482')).toHaveLength(1)
  })

  it('a check runs again from here, and the merge can wait for it', async () => {
    await page('next')
    await press('now-again')
    expect(called(host, 'github::run::rerun')).toEqual([{ repo: 'acme/shop', run_id: 482001, failed: true }])
    expect(shown(host, 'now-again')).toBe(false)
    expect(read(host, 'now-merge')).toEqual(['Merge when it passes'])
  })

  it('an answer and a yes take it off, and at the end it says so', async () => {
    const w = world()
    const p = w.day['github::pending {}']
    for (const r of p.repos) r.items = r.items.filter((c: Json) => [96, 212].includes(c.number))
    p.order = p.order.filter((r: Json) => [96, 212].includes(r.number))
    await page('next', {}, w)
    await host.type('now-answer', '4 for all of them.')
    await press('now-send')
    expect(called(host, 'github::pr::reply')).toHaveLength(1)
    expect(shown(host, 'now-212')).toBe(true)
    expect(read(host, 'just-now')).toEqual(expect.arrayContaining(['acme/mailer#96 · You answered']))
    expect(shown(host, 'all-of-it')).toBe(true)
    await host.tick(400)
    await press('now-approve')
    expect(called(host, 'github::pr::review')[0]).toMatchObject({ repo: 'acme/billing', number: 212, event: 'approve' })
    expect(read(host, 'all-done').slice(0, 2)).toEqual([
      'Nothing waits for you',
      'You went through 2 things. New ones show here.',
    ])
  })
})
