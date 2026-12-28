/** Out of draft and back, with who is asked to look at it. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, drafts, itemOf, type Json, pressed, read, shown, WIDE, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const READY = 'github::pr::ready'
const DRAFT = { repo: 'acme/shop', number: 491 }
async function open(page: string, params: Json, w: World = drafts(), options: Json = {}) {
  host = await app(w, options)
  await host.mount(page, params)
  await host.settle()
}
const press = (tag: string) => pressed(host, tag)
const label = () => host.prop('ready-go', 'text')
const said = () => host.toasts.map((t) => t.text)

describe('a draft', () => {
  it('is made ready for review, and never merged from there', async () => {
    await open('item', DRAFT)
    expect(read(host, 'standing')).toEqual([
      'It is a draft. Nobody is asked to review it yet. 2 of 18 checks still run.',
    ])
    expect([shown(host, 'ready'), shown(host, 'merge')]).toEqual([true, false])
    await press('ready')
    expect(host.prop('ready-sheet', 'title')).toBe('Who should look at #491?')
    // Whom GitHub names first is picked; nobody else, and the author is not there.
    expect(read(host, 'reviewers')).toEqual([
      'Mira',
      'Reviewed some of this before',
      'Leo',
      'Wrote some of this before',
    ])
    expect(label()).toBe('Take out of draft and ask Mira')
    await press('ready-go')
    expect(called(host, READY)).toEqual([{ ...DRAFT, reviewers: ['mira'] }])
    expect(said()).toEqual(['#491 is out of draft, and Mira was asked to look at it'])
    expect(called(host, 'github::pr::merge')).toEqual([])
    expect(host.prop('ready-sheet', 'open')).toBe(false)
    expect([shown(host, 'ready'), shown(host, 'merge')]).toEqual([false, true])
  })

  it('goes out with nobody asked, or with more', async () => {
    await open('item', DRAFT)
    await press('ready')
    await host.press('ask-mira')
    expect(label()).toBe('Take out of draft')
    await host.press('ask-leo')
    await host.press('ask-mira')
    expect(label()).toBe('Take out of draft and ask Mira and Leo')
    await host.press('ask-leo')
    await host.press('ask-mira')
    await press('ready-go')
    expect(called(host, READY)).toEqual([DRAFT])
    expect(said()).toEqual(['#491 is out of draft'])
  })

  it('that left while asking failed says exactly that', async () => {
    const w = drafts()
    w.broken[`${READY} reviewers`] = new HostError('github_error', 'Reviews may only be requested from collaborators')
    await open('item', DRAFT, w)
    await press('ready')
    await press('ready-go')
    expect(host.toasts).toMatchObject([
      {
        kind: 'error',
        text: '#491 is out of draft, but Mira was not asked: Reviews may only be requested from collaborators',
      },
    ])
    expect(shown(host, 'ready')).toBe(false)
  })

  it('that stays one keeps the sheet, with who was picked', async () => {
    const w = drafts()
    w.broken[READY] = new HostError('forbidden', 'Resource not accessible')
    await open('item', DRAFT, w)
    await press('ready')
    await press('ready-go')
    expect(said()[0]).toMatch(/^Couldn’t take #491 out of draft: /)
    expect(host.prop('ready-sheet', 'open')).toBe(true)
    expect(label()).toBe('Take out of draft and ask Mira')
    expect(shown(host, 'ready')).toBe(true)
  })

  it('goes out also when nobody can say who may be asked', async () => {
    const w = drafts()
    w.broken['github::repo::choices'] = new HostError('rate_limited', 'API rate limit exceeded')
    await open('item', DRAFT, w)
    await press('ready')
    expect(read(host, 'who-not-read')[0]).toMatch(/^Who can be asked could not be read: GitHub asks to wait/)
    expect(label()).toBe('Take out of draft')
    await press('ready-go')
    expect(called(host, READY)).toEqual([DRAFT])
  })

  it('goes in by itself after that only where GitHub allows it, and when asked to', async () => {
    const w = drafts()
    itemOf(w, 491).can.auto_merge = false
    await open('item', DRAFT, w)
    await press('ready')
    expect(shown(host, 'by-itself')).toBe(false)
    host.dispose()
    const allowed = drafts()
    const { card, pull } = itemOf(allowed, 491)
    await open('item', DRAFT, allowed)
    await press('ready')
    await host.toggle('by-itself')
    await press('ready-go')
    expect(called(host, 'github::pr::merge')).toEqual([
      { ...DRAFT, method: pull.methods[0], head_sha: card.pr.head_sha, base: 'main', auto: true },
    ])
    expect(said().at(-1)).toBe('#491 goes in when it passes')
  })

  it('does not go in by itself when who was picked could not be asked', async () => {
    const w = drafts()
    w.broken[`${READY} reviewers`] = new HostError('github_error', 'Reviews may only be requested from collaborators')
    await open('item', DRAFT, w)
    await press('ready')
    await host.toggle('by-itself')
    await press('ready-go')
    expect(called(host, READY)).toHaveLength(1)
    expect(called(host, 'github::pr::merge')).toEqual([])
    expect(said()).toEqual([
      '#491 is out of draft, but Mira was not asked, so it won’t merge by itself: Reviews may only be requested from collaborators',
    ])
  })

  it('says that it does not know, when nobody said whether who was picked was asked', async () => {
    const w = drafts()
    w.broken[`${READY} reviewers`] = new HostError('timeout', 'gh timed out after 30000 ms')
    await open('item', DRAFT, w)
    await press('ready')
    await host.toggle('by-itself')
    await press('ready-go')
    expect(called(host, 'github::pr::merge')).toEqual([])
    expect(said()).toEqual([
      '#491 is out of draft, but GitHub took too long to say whether Mira was asked, so it won’t merge by itself',
    ])
  })

  it('that is not theirs to take out has no button for it', async () => {
    const w = drafts()
    itemOf(w, 491).can.ready = false
    await open('item', DRAFT, w)
    expect([shown(host, 'ready'), shown(host, 'merge')]).toEqual([false, false])
  })

  it('waits for the person to see what came since', async () => {
    const w = drafts()
    await open('item', DRAFT, w)
    itemOf(w, 491).card.pr.head_sha = 'f'.repeat(40)
    await host.tick(120_000)
    await host.settle()
    expect(shown(host, 'moved')).toBe(true)
    expect(host.prop('ready', 'enabled')).toBe(false)
    await press('seen-it')
    await host.tick(500)
    expect(host.prop('ready', 'enabled')).toBe(true)
  })

  it('has the same button beside the list, and one at a time', async () => {
    await open('root', {}, drafts(), WIDE)
    await host.itemPress('desk-list', 'acme/shop#491')
    await host.settle()
    await press('ready')
    await press('ready-go')
    expect(called(host, READY)).toEqual([{ ...DRAFT, reviewers: ['mira'] }])
    host.dispose()
    await open('next', { key: 'acme/shop#491' })
    expect([shown(host, 'now-ready'), shown(host, 'now-merge')]).toEqual([true, false])
    await press('now-ready')
    await press('ready-go')
    expect(called(host, READY)).toEqual([{ ...DRAFT, reviewers: ['mira'] }])
    expect(read(host, 'just-now')).toEqual([
      'Just now',
      'Address form keeps what was typed',
      'acme/shop#491 · Out of draft, Mira asked',
    ])
  })

  it('is not down as asked, one at a time, when that failed', async () => {
    const w = drafts()
    w.broken[`${READY} reviewers`] = new HostError('forbidden', 'Resource not accessible')
    await open('next', { key: 'acme/shop#491' }, w)
    await press('now-ready')
    await press('ready-go')
    expect(read(host, 'just-now').at(-1)).toBe('acme/shop#491 · Out of draft, Mira not asked')
  })
})

describe('back to a draft', () => {
  const menu = (label: string) => ({
    ui: { actionMenu: (m: unknown) => (m as Json).actions.findIndex((a: Json) => a.label === label) },
  })
  const AGAIN = 'Make it a draft again'
  it('is in the menu of one that is out', async () => {
    await open('item', { repo: 'acme/shop', number: 482 }, drafts(), menu(AGAIN))
    await press('more')
    await host.settle()
    expect(called(host, READY)).toEqual([{ repo: 'acme/shop', number: 482, undo: true }])
    expect(said()).toEqual(['#482 is a draft again'])
    expect([shown(host, 'ready'), shown(host, 'merge')]).toEqual([true, false])
  })
  it('is not offered for a draft, nor to who can’t', async () => {
    await open('item', DRAFT, drafts(), menu(AGAIN))
    await press('more')
    expect(called(host, READY)).toEqual([])
    host.dispose()
    const w = drafts()
    itemOf(w, 482).can.ready = false
    await open('item', { repo: 'acme/shop', number: 482 }, w, menu(AGAIN))
    await press('more')
    expect(called(host, READY)).toEqual([])
  })
})
