/** A hold sends what its button said when the finger came down, or nothing: the page is read again while it stays. */

import { readdirSync, readFileSync } from 'node:fs'
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { markOf } from '../src/model/same'
import { app, called, DESK, read, type Worker, worker } from './fake'
import { withHands } from './hands'
import { giveInside, inside } from './inside'
import { at, deployment, type Json, world } from './world'

let host: TestHost
afterEach(() => host?.dispose())
const said = () => host.toasts.map((t) => t.text)
const writes = (w: Worker) => w.cloud.writes.map((x) => x.path.replace('/teams/team-acme/environments/', ''))
const CHANGED = 'It changed meanwhile. Nothing was sent.'
const news = () => host.emitObserved('iii-cloud::on-change', {})

describe('a page that is read again under a finger', () => {
  it('goes back to no other version than its button named', async () => {
    const w = worker(world())
    host = await app(w, {})
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(400)
    expect(host.prop('back:cour-prod', 'text')).toBe('Back to #56')
    await host.hold('back:cour-prod', ['start'])
    // Leo's #58 went live, and the worker says so.
    const all = w.cloud.deployments['cour-prod']
    for (const d of all) d.current = false
    all.unshift(
      deployment({
        n: 58,
        env: 'cour-prod',
        asked: at(0, 15, 8),
        took: 180,
        by: 'Leo',
        sha: 'feed123',
        message: 'Let go of old routes',
        current: true,
      }),
    )
    await news()
    await host.tick(1000)
    expect([writes(w), said()]).toEqual([[], [CHANGED]])
    // The button is of the next one now: with that one requests failed, so it leads to where all of them are.
    expect(host.prop('back:cour-prod', 'text')).toBe('Go back to a version')
  })
  it('restarts no other group', async () => {
    const w = giveInside(worker(world()), inside())
    host = await app(w, { env: DESK })
    await host.mount('machines', { id: 'cour-prod' })
    await host.tick(400)
    // Its memory is read again by itself every minute: a finger comes down just before that.
    await host.tick(59_300)
    expect(host.prop('restart', 'text')).toBe('Restart tracker')
    w.cloud.deaths = []
    w.cloud.calm = at(0, 15, 0)
    w.cloud.projects[0].envs[0].looping = []
    w.cloud.projects[0].envs[0].health = 'healthy'
    await host.hold('restart', ['start'])
    await host.tick(1500)
    expect(host.prop('restart', 'text')).not.toBe('Restart tracker')
    expect([writes(w), said()]).toEqual([[], [CHANGED]])
  })
  it('starts nothing that was to stop', async () => {
    const w = giveInside(worker(world()), inside())
    host = await app(w, {})
    await host.mount('settings', { id: 'cour-prod' })
    await host.tick(400)
    await host.select('sentence:1', 'power' as never)
    await host.tick(400)
    expect(host.prop('power', 'text')).toBe('Hold to stop it')
    await host.hold('power', ['start'])
    // Ana stopped it on the web page, and this page hears it.
    Object.assign(w.cloud.projects[0].envs[0], { status: 'stopped', health: 'stopped' })
    await news()
    await host.tick(1500)
    expect([writes(w), said()]).toEqual([[], [CHANGED]])
  })
  it('says so when the button went away with the finger on it', async () => {
    const w = worker(world())
    host = await app(w, {})
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(400)
    await host.hold('back:cour-prod', ['start'])
    // Somebody sent another one up: there is no way back until it is over.
    w.cloud.deployments['cour-prod'].unshift(
      deployment({
        n: 58,
        env: 'cour-prod',
        asked: at(0, 15, 8),
        by: 'Leo',
        sha: 'feed123',
        message: 'Another',
        status: 'in_progress',
        stage: 1,
      }),
    )
    await news()
    await host.tick(1000)
    expect(host.findAll('back:cour-prod')).toHaveLength(0)
    expect([writes(w), said()]).toEqual([[], [CHANGED]])
  })
  it('sends when all that moved is what is told of the same thing', async () => {
    const w = worker(world())
    host = await app(w, {})
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(400)
    await host.hold('back:cour-prod', ['start'])
    w.cloud.projects[0].envs[0].health = 'degraded'
    await news()
    await host.tick(1000)
    expect(writes(w)).toEqual(['cour-prod/deployments/dep-cour-prod-56/rollback'])
  })
})

describe('what tells one sending from another', () => {
  it('is which things they are, and all the rest of it', () => {
    expect(markOf([{ id: 'e', health: 1 }, 'x'])).toBe(markOf([{ id: 'e', health: 2 }, 'x']))
    expect(markOf([{ id: 'e' }, 'x'])).not.toBe(markOf([{ id: 'f' }, 'x']))
    expect(markOf([{ target: { id: 'a' }, serving: { id: 'b' } }])).not.toBe(
      markOf([{ target: { id: 'a' }, serving: { id: 'c' } }]),
    )
    expect(markOf([{ asks: ['a'] }])).not.toBe(markOf([{ asks: ['a', 'b'] }]))
    expect(markOf([{ handoff: 'h', acts: [1] }])).toBe(markOf([{ handoff: 'h', acts: [1, 2] }]))
  })
  it('is there for every hold: none is written beside `HoldButton`', () => {
    const files = readdirSync(`${__dirname}/../src`, { recursive: true, encoding: 'utf8' }).filter((f) =>
      f.endsWith('.tsx'),
    )
    const held = files.filter((f) => /\bonHold=/.test(readFileSync(`${__dirname}/../src/${f}`, 'utf8')))
    expect(held).toEqual(['ui/parts.tsx'])
  })
})

describe('a problem handed over, and another environment picked meanwhile', () => {
  const away = async (answer: (no: (e: unknown) => void, yes: (v: Json) => void) => void) => {
    const w = withHands(giveInside(worker(world(), { without: new Set() }), inside()), () => [])
    let end = () => {}
    w.more['iii-cloud::handoff'] = () =>
      new Promise((yes, no) => {
        end = () => answer(no, yes as (v: Json) => void)
      })
    host = await app(w, { env: DESK })
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(400)
    await host.press('hand')
    expect(read(host, 'hand-where')).toEqual(['About courier production'])
    await host.press('hand:look')
    await host.tick(200)
    const sheet = host.findAll({ type: 'Sheet' }).find((n) => n.props?.open)
    await host.emit(sheet?.id as never, 'dismiss')
    await host.press('env:supp-prod')
    await host.tick(300)
    end()
    await host.tick(300)
    return w
  }
  const open = () => host.findAll({ type: 'Sheet' }).some((n) => n.props?.open)
  it('opens no sheet over that other one, and says whose it was', async () => {
    await away((no) => no(new HostError('NO_ANSWER', 'It couldn’t be handed over')))
    expect(open()).toBe(false)
    expect(said().at(-1)).toMatch(/^courier production: /)
    // Handed over from here on, it is this one's.
    await host.press('hand')
    expect(read(host, 'hand-where')).toEqual(['About support production'])
    expect(host.findAll('hand-failed')).toHaveLength(0)
    await host.press('hand:look')
    await host.tick(100)
    expect(called(host, 'iii-cloud::handoff').map((p) => p.environment_id)).toEqual(['cour-prod', 'supp-prod'])
  })
  it('opens no page over it either', async () => {
    await away((_no, yes) => yes({ id: 'hand-2', delivered: true, session_id: 's', environment_id: 'cour-prod' }))
    expect(host.deck).toHaveLength(1)
    expect(said().at(-1)).toBe('An agent works on courier production')
  })
})
