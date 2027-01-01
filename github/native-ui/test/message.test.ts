/** What the Chat shows for a pull request that an agent opened, readied or merged: from the calls, then from GitHub. */
import type { MessageCall } from '@iii-dev/native-ui'
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { footOf, latest, toldBy, words } from '../src/told'
import { app, called, deck, itemOf, type Json, NOW, read, SECOND, shown, type World, world } from './fake'

let host: TestHost
let used = false
afterEach(() => {
  if (!used) return
  used = false
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const URL = 'https://github.com/acme/shop/pull/482'
const call = (fn: 'create' | 'ready' | 'merge', input: Json = {}, output: Json = {}): MessageCall => ({
  fn: `github::pr::${fn}`,
  input: { repo: 'acme/shop', number: 482, ...input },
  output: fn === 'create' ? { output: `${URL}\n`, ...output } : { output: '', ...output },
  state: 'done',
})
const OPENED = call('create', { number: undefined, title: 'Retry warehouse-api', head: 'warehouse-backoff' })

/** Its checks are as `outcomes` has them, and what follows from that. */
function checks(w: World, ...outcomes: string[]) {
  const item = itemOf(w, 482)
  item.read_at = new Date(NOW + 60 * SECOND).toISOString()
  item.pull.checks.forEach((c: Json, i: number) => {
    c.outcome = outcomes[i] ?? 'passed'
  })
  const n = (o: string) => item.pull.checks.filter((c: Json) => c.outcome === o).length
  Object.assign(item.card.pr.checks, { passed: n('passed'), failed: n('failed'), running: n('running'), broken: [] })
  item.pull.merge_state = n('passed') === 5 ? 'CLEAN' : 'BLOCKED'
  return item
}
/** Mira, who had approved it, asks for a change. */
function changes(w: World) {
  const item = itemOf(w, 482)
  item.read_at = new Date(NOW + 90 * SECOND).toISOString()
  for (const o of item.card.pr.opinions) o.approved = false
}
async function chat(w: World, calls: MessageCall[] = [OPENED], width = 660) {
  host = await app(w)
  used = true
  await host.mountMessage('pull', calls, { w: width })
  await host.settle()
}
const crew = () => host.prop('checks', 'items') as Json[]

describe('one pull request', () => {
  it('is declared for what an agent does to one, and only reads that one by itself', async () => {
    await chat(world())
    expect(host.ready.messages).toEqual([
      {
        id: 'pull',
        of: ['github::pr::create', 'github::pr::ready', 'github::pr::merge'],
        when: 'done',
        catalog: 10,
        reads: ['github::item'],
      },
    ])
    expect(called(host, 'github::item')).toEqual([{ repo: 'acme/shop', number: 482 }])
    expect(called(host, 'github::pending')).toEqual([])
  })

  it('says who approved it, what it changes, and has an i for each check until the last is in', async () => {
    const w = world()
    checks(w, 'passed', 'passed', 'passed', 'passed', 'running')
    await chat(w)
    expect([host.prop('head', 'title'), host.prop('head', 'code')]).toEqual(['acme/shop', '#482'])
    expect(read(host, 'title')).toEqual(['Retry warehouse-api with backoff'])
    expect(read(host, 'line')).toEqual(['Mira approved. 52 lines more, 12 less'])
    expect(crew()).toEqual([
      { state: 'done', label: 'Lint' },
      { state: 'done', label: 'Unit tests' },
      { state: 'done', label: 'Integration' },
      { state: 'done', label: 'Build' },
      { state: 'active', label: 'e2e phone' },
    ])
    expect(host.prop('checks', 'label')).toBe('4 of 5 passed, 1 running')
    expect(read(host, 'foot')).toEqual(['1 check to go'])
    expect(shown(host, 'merge')).toBe(false)

    checks(w)
    await host.tick(20 * SECOND)
    expect(crew().at(-1)).toEqual({ state: 'done', label: 'e2e phone' })
    expect(read(host, 'stands')).toEqual(['All 5 checks passed'])
    expect(shown(host, 'merge')).toBe(true)
  })

  it('merges after a second yes, the commit that was there, and then says so', async () => {
    const w = world()
    checks(w)
    await chat(w)
    await host.press('merge')
    expect(called(host, 'github::pr::merge')).toEqual([])
    expect(read(host, 'asks')[0]).toBe('Squash into main?')
    const inside = (tag: string) =>
      Object.values(host.find(tag).slots ?? {})
        .flat()
        .map((n) => n.props?.testTag)
    // The last button is where Merge was. With no room for both beside the question, whole, they go under it.
    expect([inside('asks'), inside('answers')]).toEqual([
      ['question', 'answers'],
      ['yes', 'no'],
    ])
    expect(host.find('asks').props).toMatchObject({ wrap: true, justify: 'spaceBetween' })
    expect(host.find('question').props?.weight ?? 0).toBe(0)
    await host.press('no')
    expect([called(host, 'github::pr::merge'), shown(host, 'merge')]).toEqual([[], true])
    await host.press('merge')
    await host.press('yes')
    await host.settle()
    expect(called(host, 'github::pr::merge')).toEqual([
      { repo: 'acme/shop', number: 482, method: 'squash', head_sha: itemOf(w, 482).card.pr.head_sha, base: 'main' },
    ])
    expect(read(host, 'stands')).toEqual(['Merged into main'])
    expect(shown(host, 'merge')).toBe(false)
  })

  it('is read again before it asks: what a review said since is in sight at the second press', async () => {
    const w = world()
    checks(w)
    await chat(w)
    expect(read(host, 'line')).toEqual(['Mira approved. 52 lines more, 12 less'])
    changes(w)
    await host.press('merge')
    await host.settle()
    expect(called(host, 'github::item').at(-1)).toEqual({ repo: 'acme/shop', number: 482, fresh: true })
    expect(read(host, 'line')).toEqual(['Mira asked for a change. 52 lines more, 12 less'])
    expect(shown(host, 'asks')).toBe(true)
  })

  it('asks nothing when a check failed again on the same commit, before the press or after it', async () => {
    const w = world()
    checks(w)
    await chat(w)
    checks(w, 'failed')
    await host.press('merge')
    await host.settle()
    expect([shown(host, 'asks'), shown(host, 'merge')]).toEqual([false, false])
    expect(read(host, 'stands')).toEqual(['1 of 5 checks failed'])
    host.dispose()

    checks(w)
    await chat(w)
    await host.press('merge')
    await host.settle()
    expect(shown(host, 'asks')).toBe(true)
    checks(w, 'failed')
    await host.tick(10 * 60 * SECOND)
    expect([shown(host, 'asks'), read(host, 'stands')]).toEqual([false, ['1 of 5 checks failed']])
    expect(called(host, 'github::pr::merge')).toEqual([])
  })

  it('asks nothing when GitHub can’t be asked again, and says so', async () => {
    const w = world()
    checks(w)
    await chat(w)
    w.broken['github::item'] = new HostError('offline', 'No network')
    await host.press('merge')
    await host.settle()
    expect(shown(host, 'asks')).toBe(false)
    expect(JSON.stringify(host.toasts)).toContain('Couldn’t look at #482 again')
  })

  it('that didn’t go in keeps its button', async () => {
    const w = world()
    checks(w)
    w.broken['github::pr::merge'] = new HostError('head_moved', 'A newer commit is there')
    await chat(w)
    await host.press('merge')
    await host.press('yes')
    await host.settle()
    expect(shown(host, 'merge')).toBe(true)
    expect(JSON.stringify(host.toasts)).toContain('Couldn’t merge #482')
  })

  it('with a check that failed says how many, and leads to them', async () => {
    await chat(world())
    expect(read(host, 'stands')).toEqual(['1 of 5 checks failed'])
    expect(crew().at(-1)?.state).toBe('failed')
    await host.press('see')
    expect(deck(host).at(-1)).toEqual(['item', { repo: 'acme/shop', number: 482, tab: 'checks' }])
  })

  it('its number opens it', async () => {
    await chat(world())
    await host.press('head')
    expect(deck(host).at(-1)).toEqual(['item', { repo: 'acme/shop', number: 482 }])
  })

  it('is what the call said while GitHub can’t be asked', async () => {
    const w = world()
    w.broken['github::item'] = new HostError('offline', 'No network')
    await chat(w)
    expect([read(host, 'title'), read(host, 'line')]).toEqual([['Retry warehouse-api'], ['Open']])
    expect([shown(host, 'checks'), shown(host, 'foot')]).toEqual([false, false])
  })

  it('has names under its checks only where they fit', async () => {
    const w = world()
    const item = itemOf(w, 482)
    item.pull.checks = Array.from({ length: 6 }, (_, i) => ({ ...item.pull.checks[0], name: `Check ${i}` }))
    await chat(w, [OPENED], 300)
    expect(crew()).toEqual(Array(6).fill({ state: 'done' }))
  })
})

describe('several of one answer', () => {
  it('are a list, and nothing is asked', async () => {
    const other = call('create', { title: 'Longer waits' }, { output: 'https://github.com/acme/mailer/pull/96' })
    await chat(world(), [OPENED, { ...other, input: { ...other.input, repo: 'acme/mailer' } }, call('merge')])
    const rows = host.findAll({ type: 'ListRow' }).map((r) => [host.prop(r.id, 'title'), host.prop(r.id, 'subtitle')])
    expect(rows).toEqual([
      ['Retry warehouse-api', 'acme/shop #482, merged'],
      ['Longer waits', 'acme/mailer #96, open'],
    ])
    expect(called(host, 'github::item')).toEqual([])
  })
})

describe('what a call says', () => {
  it('its number is read off the address gh prints, also of another host', () => {
    const there = call(
      'create',
      { repo: 'git.acme.example/shop/web' },
      { output: 'https://git.acme.example/shop/web/pull/7' },
    )
    expect(toldBy(there)).toMatchObject({ repo: 'git.acme.example/shop/web', number: 7, did: 'opened' })
    expect(toldBy(call('create', {}, { output: 'a pull request already exists' }))).toBeNull()
    expect(toldBy(call('merge', {}, { unchanged: true }))).toBeNull()
    expect(toldBy(call('merge', { auto: true }))?.did).toBe('later')
    expect(toldBy(call('ready', { undo: true }))?.did).toBe('draft')
  })

  it('each one is a line, with the last that was done to it', () => {
    const all = [OPENED, call('ready')].map((c) => toldBy(c)).filter((t) => !!t)
    expect(latest(all)).toHaveLength(1)
    expect(words(all)).toBe('acme/shop #482 Retry warehouse-api: Ready for review')
  })

  it('a rule that holds it is said under what passed', () => {
    const item = (more: Json, pr: Json = {}) =>
      ({
        card: {
          state: 'OPEN',
          pr: { checks: { total: 5, passed: 5, failed: 0, cancelled: 0, running: 0, broken: [] }, ...pr },
        },
        pull: { base: 'main', checks: [], mergeState: 'BLOCKED', methods: [], ...more },
        can: { merge: true, autoMerge: false },
      }) as never
    expect(footOf(item({}))).toEqual({ text: 'All 5 checks passed', why: 'A rule of main holds it.' })
    expect(footOf(item({ inQueue: true }))).toEqual({ text: 'In the queue of main' })
    expect(footOf(item({}, { draft: true }))).toEqual({ text: 'Still a draft', why: 'All 5 checks passed' })
    expect(footOf(item({}, { conflicts: true }))).toEqual({ text: 'Conflicts with main' })
  })
})
