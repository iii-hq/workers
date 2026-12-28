/** The widgets on Home: what each says at its sizes, and where a touch goes. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, deck, type Json, NOW, pressed, read, SECOND, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const BOX = {
  S: { size: 'S', w: 171, h: 171 },
  M: { size: 'M', w: 358, h: 171 },
  L: { size: 'L', w: 358, h: 358 },
} as const
async function widget(id: string, size: keyof typeof BOX, w: World = world(), params: Json = {}) {
  host = await app(w)
  const inst = await host.mountWidget(id, params, BOX[size])
  await host.settle()
  return inst
}
const press = (tag: string) => pressed(host, tag)
const ALL = { type: 'Widget' }
const root = () => host.find({ type: 'Widget' }).props as Json

describe('the widgets', () => {
  it('how many wait, by repository', async () => {
    await widget('waiting', 'S')
    expect(read(host, ALL)).toEqual(expect.arrayContaining(['7', 'in 3 repositories']))
  })

  it('a check that stops one, and Run again', async () => {
    const w = world()
    await widget('stopped', 'S', w)
    expect(read(host, ALL)).toEqual(['#482', 'e2e phone failed', 'Mira approved', 'Run again'])
    expect(root()).toMatchObject({
      tone: 'danger',
      open: 'item',
      openParams: { repo: 'acme/shop', number: 482, tab: 'checks' },
    })
    await press('widget-again')
    expect(called(host, 'github::run::rerun')).toEqual([{ repo: 'acme/shop', run_id: 482001, failed: true }])
    expect(read(host, 'stopped-what')).toEqual(['e2e phone runs again'])
    const item = w.day['github::item {"number":482,"repo":"acme/shop"}']
    item.read_at = new Date(NOW + 60 * SECOND).toISOString()
    item.card.pr.checks = { ...item.card.pr.checks, failed: 0, passed: 5, running: 0, broken: [] }
    await host.tick(60 * SECOND)
    expect(read(host, 'stopped-what')).toEqual(['e2e phone passed'])
  })

  it('nothing is stopped', async () => {
    const w = world()
    for (const r of w.day['github::pending {}'].repos) r.items = r.items.filter((c: Json) => c.number !== 482)
    await widget('stopped', 'S', w)
    expect(read(host, 'stopped-what')).toEqual(['Nothing is stopped'])
    expect(shown(host, 'widget-again')).toBe(false)
    expect(root().open).toBe('root')
  })

  it('the next one, with its answer a touch away', async () => {
    await widget('next', 'M')
    expect(root().badge).toBe('7 left')
    expect(read(host, 'next-title')).toEqual(['Retry warehouse-api with backoff'])
    expect(read(host, 'next-do')).toEqual(['See why'])
    await press('next-later')
    expect(read(host, 'next-title')).toEqual(['Keep at most 4 SMTP connections'])
    await press('next-do')
    expect(deck(host).at(-1)).toEqual(['next', { key: 'acme/mailer#96' }])
    expect(shown(host, 'now-96')).toBe(true)
  })

  it('the newest artifact with pictures, and before with after when there is room', async () => {
    await widget('built', 'M')
    expect(root()).toMatchObject({
      badge: '#482',
      open: 'artifact',
      openParams: { repo: 'acme/shop', number: 482, artifact: 1 },
    })
    expect(read(host, ALL)).toEqual(
      expect.arrayContaining(['Checkout with a slow warehouse', '4 pictures and 1 video']),
    )
    expect(called(host, 'github::pr::artifact')).toEqual([])
    host.dispose()
    await widget('built', 'L')
    expect(read(host, ALL)).toEqual(expect.arrayContaining(['Before', 'After', 'Pull request']))
    expect(host.findAll({ type: 'Image' })).toHaveLength(2)
    // Home shows too little of it to say yes there: which one it is, and the way to it.
    expect(host.findAll({ type: 'Button' })).toHaveLength(1)
    expect(read(host, 'built-of')).toEqual(['acme/shop#482 Retry warehouse-api with backoff'])
    await press('built-open')
    expect(deck(host).at(-1)).toEqual(['item', { repo: 'acme/shop', number: 482 }])
    expect(called(host, 'github::pr::review')).toEqual([])
  })

  it('the repositories, and why each waits', async () => {
    await widget('repositories', 'L')
    const [list] = host.findAll({ type: 'List' })
    expect((list.items as Json[]).map((r) => [r.key, r.why, r.many])).toEqual([
      ['acme/shop', 'Mira approved, 1 of 5 checks failed on #482', '3'],
      ['acme/mailer', 'Leo asks a question on line 31', '2'],
      ['acme/billing', 'Leo wants your review, 2 lines', '2'],
      ['acme/docs', 'quiet', ''],
    ])
    expect(root().badge).toBe('4 that you follow')
    await host.itemPress(list.id, 'acme/mailer')
    expect(deck(host).at(-1)).toEqual(['repo', { repo: 'acme/mailer' }])
  })

  it('what goes out next, and what holds it', async () => {
    await widget('release', 'M')
    expect(root()).toMatchObject({
      title: 'Release 2.4',
      badge: '18 Dec',
      open: 'repo',
      openParams: { repo: 'acme/shop', milestone: 'Release 2.4' },
    })
    expect(read(host, 'release-in')).toEqual(['11 of 14 in'])
    expect(read(host, ALL)).toEqual(expect.arrayContaining(['#482', '#470']))
    host.dispose()
    await widget('release', 'M', world(), { repo: 'acme/docs' })
    expect(read(host, 'release-none')).toEqual(['No milestone is open in acme/docs'])
  })

  it('what the agents have open', async () => {
    await widget('agents', 'M')
    expect(root().badge).toBe('4 open')
    expect(read(host, 'by-agent-482')).toEqual(['Retry warehouse-api with backoff', '1 check failed'])
    expect(read(host, 'by-agent-212')).toEqual(['Invoice footer for 2027', 'your review'])
    await host.press(host.find('by-agent-482').slots?.children?.[0].id as number)
    await host.settle()
    expect(deck(host).at(-1)).toEqual(['item', { repo: 'acme/shop', number: 482 }])
  })

  it.each([
    'waiting',
    'stopped',
    'next',
    'built',
    'repositories',
    'release',
    'agents',
  ])('%s says why there is nothing to show', async (id) => {
    await widget(
      id,
      id === 'waiting' || id === 'stopped' ? 'S' : id === 'repositories' ? 'L' : 'M',
      world({ broken: { 'github::pending': new HostError('not_signed_in', 'x') } }),
    )
    expect(read(host, ALL).join(' ')).toMatch(/not signed in/i)
  })
})
