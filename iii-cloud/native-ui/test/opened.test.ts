/**
 * What a widget opens as the first thing after the app starts: the app gives its page first and the root under it after,
 * and the page reads all the same. And a hold waits for what its page still reads, for ten seconds at most.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, hold, PHONE, paths, read, tagged, tight, type Worker, worker } from './fake'
import { giveInside, inside } from './inside'
import { answerSaid } from './logs'
import { type Json, MINUTE, status, type World, world } from './world'

const SECOND = 1000
let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const CELLS = {
  S: { size: 'S', w: 170, h: 118 },
  M: { size: 'M', w: 352, h: 118 },
  L: { size: 'L', w: 352, h: 300 },
  XL: { size: 'XL', w: 716, h: 300 },
} as const
type Size = keyof typeof CELLS
const ALL: [string, readonly Size[]][] = [
  ['needs', ['M', 'S', 'L']],
  ['serving', ['S', 'M']],
  ['day', ['M', 'L']],
  ['everyone', ['L', 'XL']],
  ['speed', ['S']],
  ['memory', ['S']],
  ['week', ['L', 'XL']],
  ['repeats', ['L', 'M']],
  ['queue', ['S']],
]
/** A worker that can all of it. */
function whole(cloud: World = world()): Worker {
  const w = giveInside(worker(cloud), inside())
  w.without = new Set()
  w.more['iii-cloud::logs::said'] = (p) => answerSaid(p as Json)
  return w
}
/** What a widget says it opens. */
async function door(w: Worker, id: string, size: Size): Promise<[string, Json]> {
  host = await app(w)
  await host.mountWidget(id, {}, CELLS[size])
  await host.tick(1000)
  const { open, openParams } = host.find(`home-${id}`).props as Json
  host.dispose()
  return [open as string, (openParams ?? {}) as Json]
}
/** The pages as the app gives them, in the order it does; the first of `pages` is the one on top. */
async function start(w: Worker, pages: readonly [string, Json][], env: Json = PHONE, wait = 3000): Promise<void> {
  host = await app(w, { env })
  for (const [page, params] of pages) await host.mount(page, params as never)
  // On the device the order they come in isn't the one they lie in.
  host.deck.reverse()
  await host.tick(wait)
}
const top = () => (host.deck[host.deck.length - 1] as unknown as { inst: number }).inst
const turns = () =>
  host.findAll({ type: 'Spinner' } as never, { within: top() }).filter((n) => n.props?.visible !== false)
const there = (tag: string) => host.findAll(tag).length > 0
/** A worker whose answers to `which` never come. */
function mute(which: RegExp, w = whole()): Worker {
  const before = w.more['iii-cloud::api']
  w.more['iii-cloud::api'] = (p, h) => (which.test(String(p.path)) ? new Promise(() => {}) : before(p, h))
  return w
}

describe('a widget pressed first of all', () => {
  for (const [id, sizes] of ALL)
    for (const size of sizes)
      it(`${id} ${size} opens a page of its own, which reads though the root came after it`, async () => {
        const [page, params] = await door(whole(), id, size)
        expect(page).not.toBe('root')
        await start(whole(), [[page, params]])
        const alone = [read(host), [...new Set(paths(host))].sort()]
        host.dispose()
        await start(whole(), [
          [page, params],
          ['root', {}],
        ])
        expect(turns()).toEqual([])
        expect([...new Set(paths(host))].sort()).toEqual(alone[1])
        // It goes on, and the root under it asks nothing of its own.
        const before = paths(host).length
        await host.tick(3 * MINUTE)
        expect(paths(host).length).toBeGreaterThan(before)
        expect(paths(host).filter((p) => !alone[1].includes(p))).toEqual([])
      })

  it('opens no root where something stands in the way either, but what says so', async () => {
    const { connection } = status()
    const out = { ...(connection as Json), status: 'signed_out', user: null, teams: [] }
    const down = world()
    down.refused = { '/projects/summary': { status: 503, code: 'X', message: 'x' } }
    const ways: [Worker, string][] = [
      [{ ...whole(), status: status({ connection: out }) }, 'Sign in'],
      [whole(world({ projects: [] })), 'No project yet'],
      [whole(down), 'Couldn’t read your projects'],
    ]
    for (const [w, says] of ways)
      for (const [id, sizes] of ALL)
        for (const size of sizes) {
          const [page, params] = await door(w, id, size)
          expect([id, size, page]).toEqual([
            id,
            size,
            ['everyone', 'week'].includes(id) ? expect.stringMatching(/^(day|week)$/) : 'needs',
          ])
          if (size !== sizes[0] || !['needs', 'everyone', 'week', 'day'].includes(id)) continue
          await start(w, [
            [page, params],
            ['root', {}],
          ])
          expect(read(host).join(' '), `${id}: ${says}`).toContain(says)
          host.dispose()
        }
    host = await app(whole())
  })
})

describe('the two pages that only a widget opens', () => {
  it('the week has each environment’s part of it, and leads to its deploys', async () => {
    await start(whole(), [['week', {}]])
    expect(read(host, 'week-title')[0]).toMatch(/^\d+ went live$/)
    const parts = tagged(host, 'week:')
    expect(parts).toContain('cour-prod')
    // What each sent up is what the whole says.
    const live = (says: string) => Number(/(\d+) went live/.exec(says)?.[1] ?? 0)
    const sum = parts.reduce((n, id) => n + live(read(host, `week:${id}`)[1]), 0)
    expect(sum).toBe(live(read(host, 'week-title')[0]))
    await host.press('week:cour-prod')
    expect(host.deck.at(-1)).toMatchObject({ name: 'env', params: { id: 'cour-prod', tab: 'deploys' } })
  })
  it('the week says that another went live after what failed, also where that was the one from before, put back', async () => {
    const w = whole()
    const all = w.cloud.deployments['cour-prod'].sort((a, b) => Number(a.number) - Number(b.number))
    const [first, failed, after] = all.slice(-3)
    failed.status = 'failed'
    Object.assign(after, { type: 'rollback', rollback_of: first.id })
    await start(w, [['week', {}]])
    expect(read(host, 'week:cour-prod').join(' ')).toMatch(/1 failed, another went live within a day/)
    expect(read(host).join(' ')).not.toMatch(/fixed/)
  })
  it('the week names the one that can’t be read, and doesn’t count it', async () => {
    const w = whole()
    w.cloud.refused['/cour-prod/deployments'] = { status: 503, code: 'DOWN', message: 'x' }
    await start(w, [['week', {}]])
    expect(read(host, 'week-title')[0]).toMatch(/^At least \d+ went live$/)
    expect(read(host, 'week-text')).toEqual(['Couldn’t read courier production'])
    expect(read(host, 'week:cour-prod')[1]).toBe('Couldn’t read it: iii cloud has a problem of its own')
  })
  it('what needs you is the list the first page has, on any width', async () => {
    await start(whole(), [['root', {}]])
    const needs = [...tagged(host, 'failing:'), ...tagged(host, 'held:')]
    const head = read(host, 'headline')
    host.dispose()
    expect(needs.length).toBeGreaterThan(1)
    for (const env of [PHONE, FOLD, DESK]) {
      await start(whole(), [['needs', {}]], env)
      expect([...tagged(host, 'failing:'), ...tagged(host, 'held:')]).toEqual(needs)
      expect(read(host, 'headline')).toEqual(head)
      host.dispose()
    }
    host = await app(whole())
  })
})

describe('which page reads', () => {
  /** What the newest reading of each path was asked for, since now. */
  const next = async (ms = 3 * MINUTE) => {
    const before = paths(host).length
    await host.tick(ms)
    return paths(host).slice(before).join(' ')
  }
  it('is not the root again until nothing is over it', async () => {
    await start(whole(), [
      ['data', { id: 'cour-prod' }],
      ['root', {}],
    ])
    expect(await next()).toContain('/cour-prod/resources')
    expect(await next()).not.toContain('/handoffs')
    const over = top()
    await host.unmount(over)
    await host.tick(1000)
    expect(there('home')).toBe(true)
    expect(turns()).toEqual([])
    expect(await next()).not.toContain('/resources')
  })
  it('is each of those the app brings back at once, in whatever order: none waits for ever', async () => {
    const pages: [string, Json][] = [
      ['data', { id: 'cour-prod' }],
      ['machines', { id: 'docs-prod' }],
      ['root', {}],
    ]
    for (const order of [pages, [...pages].reverse(), [pages[1], pages[2], pages[0]]]) {
      await start(whole(), order)
      const asked = await next()
      expect(asked).toContain('/cour-prod/resources')
      expect(asked).toContain('/docs-prod/machines')
      host.dispose()
    }
    host = await app(whole())
  })
  it('is only the one a person opened over another', async () => {
    host = await app(whole(), { env: PHONE })
    await host.mount('root')
    await host.tick(2000)
    await host.mount('data', { id: 'cour-prod' })
    await host.tick(2000)
    await host.mount('machines', { id: 'docs-prod' })
    await host.tick(2000)
    const asked = await next()
    expect(asked).toContain('/docs-prod/machines')
    expect(asked).not.toContain('/cour-prod/resources')
  })
  it('is every one of them where the app is open in two places', async () => {
    host = await app(whole(), { env: PHONE })
    await host.mount('root')
    await host.tick(2000)
    await host.mount('data', { id: 'cour-prod' })
    await host.tick(2000)
    await host.mount('root')
    await host.tick(2000)
    expect(await next()).toContain('/cour-prod/resources')
  })
})

describe('a hold whose page still reads', () => {
  const back = (w: Worker, env: Json = PHONE, wait = 1000) => start(w, [['back', { env: 'cour-prod' }]], env, wait)
  const enabled = (tag: string) => host.prop(tag, 'enabled') !== false && !host.prop(tag, 'loading')
  const writes = () => called(host, 'iii-cloud::api::write')
  for (const env of [PHONE, FOLD, DESK])
    it(`going back waits for what comes back, and says so, at ${env.width}`, async () => {
      await back(mute(/\/rollback$/), env)
      expect(read(host, 'then')).toEqual(['Reading what comes back…'])
      expect(enabled('hold-back')).toBe(false)
      await expect(hold(host, 'hold-back')).rejects.toThrow('not enabled')
      expect(writes()).toEqual([])
      // Not for ever: a person in trouble goes back without it.
      await host.tick(10 * SECOND)
      expect(read(host, 'no-preview')).toEqual(['Couldn’t read what comes back'])
      expect(read(host, 'then')[0]).toMatch(/^Couldn’t read what comes back\. #57 serves until then\./)
      expect(tight(host)).toEqual([])
      await hold(host, 'hold-back')
      expect(writes()).toHaveLength(1)
    })
  it('waits for what changes too, and for nothing once both are there', async () => {
    const w = whole()
    w.more['iii-cloud::version::changes'] = () => new Promise(() => {})
    await back(w)
    expect(read(host, 'then')).toEqual(['Reading what changes…'])
    expect(enabled('hold-back')).toBe(false)
    await host.tick(10 * SECOND)
    expect(read(host, 'then')[0]).toMatch(/^Couldn’t read what changes\. #57/)
    expect(enabled('hold-back')).toBe(true)
    host.dispose()
    await back(whole())
    expect(read(host, 'then')[0]).toMatch(/^#57 serves until then\./)
    expect(enabled('hold-back')).toBe(true)
  })
  it('waits again for another version', async () => {
    await back(mute(/dep-cour-prod-54\/rollback$/))
    expect(enabled('hold-back')).toBe(true)
    await host.press('earlier')
    await host.tick(500)
    expect(read(host, 'back-title')).toEqual(['Back to #54'])
    expect(enabled('hold-back')).toBe(false)
    await host.tick(10 * SECOND)
    expect(enabled('hold-back')).toBe(true)
  })
  it('a version that got its value waits for what else it does, and says so', async () => {
    const NAME = 'CHAT_WEBHOOK_SECRET'
    const send = 'send:dep-supp-prod-88'
    await start(mute(/\/plan$/), [['deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' }]], PHONE, 1000)
    await hold(host, `copy:${NAME}`)
    await host.tick(500)
    expect(read(host, 'go-says')).toEqual(['Reading what it asks…'])
    expect(enabled(send)).toBe(false)
    await host.tick(10 * SECOND)
    expect(read(host, 'unread')).toEqual(['What else it does couldn’t be read.', 'Try again'])
    expect(read(host, 'go-says')).toEqual(['#87 serves until it is ready.'])
    expect(enabled(send)).toBe(true)
    // On its environment's page the same hold turns meanwhile.
    host.dispose()
    await start(mute(/\/plan$/), [['env', { id: 'supp-prod' }]], PHONE, 1000)
    await host.type(`value:${NAME}`, 'x-1')
    await host.press(`give:${NAME}`)
    await host.tick(500)
    expect(enabled(send)).toBe(false)
    await host.tick(10 * SECOND)
    expect(enabled(send)).toBe(true)
  })
  it('another size waits for what the machine used', async () => {
    await start(mute(/\/machines\/usage$/), [['machine', { id: 'cour-prod', group: 'live' }]], PHONE, 1000)
    await host.slide('size', [2])
    expect(read(host, 'would')).toEqual(['Reading what it used…'])
    expect(enabled('resize')).toBe(false)
    await host.tick(10 * SECOND)
    expect(read(host, 'would')).toEqual(['Couldn’t read what it used, nor if this is enough.'])
    expect(enabled('resize')).toBe(true)
  })
})

describe('everyone’s day on Home', () => {
  it('has every hour at the same place in each row, whatever its number', async () => {
    host = await app(whole())
    for (const size of ['L', 'XL'] as const) {
      const inst = await host.mountWidget('everyone', {}, CELLS[size])
      await host.tick(600)
      const lanes = tagged(host, 'lane:', 'home-everyone')
      const wide = lanes.map((id) => {
        const row = host.find(`lane:${id}`) as unknown as { slots: Record<string, { type: string; props: Json }[]> }
        const [last] = Object.values(row.slots).flat().slice(-1)
        return [last.props.text, last.props.width]
      })
      expect(new Set(wide.map(([text]) => String(text).length)).size).toBeGreaterThan(1)
      expect(new Set(wide.map(([, w]) => w))).toEqual(new Set([13 * 4]))
      await host.unmountWidget(inst)
    }
  })
})
