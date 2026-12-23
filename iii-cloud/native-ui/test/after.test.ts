/** What became of a version that waited: which one it went on as, what that one came to, and where the page goes after a yes. */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, hold, read, type Worker, worker } from './fake'
import { withHands } from './hands'
import { giveInside, inside, SECRET } from './inside'
import { at, deployment, type Json, MINUTE, NOW, world } from './world'

let host: TestHost
afterEach(() => host?.dispose())
const said = () => host.toasts.map((t) => t.text)
const page = () => host.deck.map((c) => [c.name, (c.params as Json)?.id])
/** #88 of support has what it waited for. */
const ready = (): Worker => {
  const w = worker(world())
  const of = inside()
  of.values['supp-prod'].CHAT_WEBHOOK_SECRET = { type: 'secret', value: SECRET, at: 1, by: 'Ana' }
  w.cloud.deployments['supp-prod'][0].plan_issues = []
  return giveInside(w, of)
}
const leo = (n: number, more: Json = {}) =>
  deployment({
    n,
    env: 'supp-prod',
    asked: NOW,
    by: 'Leo',
    sha: 'feed123',
    message: 'Leo’s own',
    status: 'in_progress',
    stage: 1,
    more,
  })
/** Something it asks a yes for, besides the secret it lacks. */
const OVERRIDE = { code: 'OVERRIDE_CONFLICT', severity: 'block', message: 'The file changes its health check.' }
const open88 = async (w: Worker) => {
  host = await app(w, {})
  await host.mount('deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' })
  await host.tick(500)
}

describe('a version that another one took over', () => {
  const after = async (status: string, more: Json = {}, known = true) => {
    const w = giveInside(worker(world()), inside())
    const all = w.cloud.deployments['supp-prod']
    const [d] = all
    const asks = [...(d.plan_issues as Json[]), OVERRIDE]
    d.plan_issues = asks
    Object.assign(d, { status: 'replaced', replaced_by: known ? 'dep-supp-prod-89' : null })
    all.unshift({
      ...structuredClone(d),
      id: 'dep-supp-prod-89',
      number: 89,
      status,
      replaced_by: null,
      plan_issues: status === 'needs_action' ? asks : [],
      ...more,
    })
    await open88(w)
    return [read(host, 'version-title')[0], read(host, 'never-live')[0]]
  }
  it('says what that one came to', async () => {
    expect(await after('ready', { current: true })).toEqual([
      '#88 went up as #89',
      'It was approved and went up as #89',
    ])
    host.dispose()
    expect(await after('failed')).toEqual([
      '#88 was sent as #89, which failed',
      'It was approved and was sent as #89, which failed',
    ])
    host.dispose()
    expect((await after('needs_action'))[1]).toBe('It was approved and was sent as #89, which waits')
    host.dispose()
    expect((await after('canceled'))[1]).toBe('It was approved and was sent as #89, which was canceled')
  })
  it('was approved only where iii cloud says which one it became', async () => {
    expect((await after('ready', { current: true }, false))[1]).toBe('It was sent again and went up as #89')
  })
  it('isn’t one that came later still, with the same commit', async () => {
    const w = giveInside(worker(world()), inside())
    const all = w.cloud.deployments['supp-prod']
    const [d] = all
    Object.assign(d, { status: 'replaced', replaced_by: null })
    all.unshift(
      { ...structuredClone(d), id: 'dep-supp-prod-91', number: 91, status: 'ready', current: true, plan_issues: [] },
      leo(90, { status: 'failed' }),
    )
    await open88(w)
    expect([read(host, 'version-title')[0], read(host, 'never-live')]).toEqual([
      '#88 never went live',
      ['#90 took its place before it went live'],
    ])
  })
})

describe('somebody else’s version a second later', () => {
  it.each([
    ['a yes', 'send:dep-supp-prod-88', false],
    ['a yes, whose answer says no version', 'send:dep-supp-prod-88', true],
    ['another try', 'retry', false],
    ['another try, whose answer says no version', 'retry', true],
  ])('isn’t where the page goes after %s', async (_, tag, mute) => {
    const w = ready()
    if (tag === 'retry') {
      const [d] = w.cloud.deployments['supp-prod']
      Object.assign(d, { status: 'failed', finished_at: d.created_at })
    }
    w.cloud.mute = mute
    const was = w.more['iii-cloud::api::write']
    w.more['iii-cloud::api::write'] = (p, h) => {
      const out = was(p, h)
      w.cloud.deployments['supp-prod'].unshift(leo(90))
      return out
    }
    await open88(w)
    await hold(host, tag)
    await host.tick(500)
    expect(page()).toEqual([['deploy', 'dep-supp-prod-89']])
  })
  it('isn’t followed where the one that was sent isn’t in the list', async () => {
    const w = ready()
    w.more['iii-cloud::api::write'] = () => {
      w.cloud.deployments['supp-prod'].unshift(leo(90))
      return { status: 202, body: {} }
    }
    await open88(w)
    await hold(host, 'send:dep-supp-prod-88')
    await host.tick(500)
    expect(page()).toEqual([['deploy', 'dep-supp-prod-88']])
  })
})

describe('a way back', () => {
  it('goes to one that is older than the twenty newest', async () => {
    const w = worker(world())
    const all = w.cloud.deployments['cour-prod']
    for (let i = 0; i < 15; i++)
      all.push(
        deployment({
          n: 20 + i,
          env: 'cour-prod',
          asked: at(-27, 1 + i),
          took: 60,
          by: 'Leo',
          sha: `aa0000${i}`,
          message: 'Older',
        }),
      )
    all.sort((a, b) => Number(b.number) - Number(a.number))
    const old = all.filter((d) => d.status === 'ready' && !d.current).at(-1) as Json
    expect(all.indexOf(old)).toBeGreaterThan(20)
    host = await app(w, {})
    await host.mount('back', { env: 'cour-prod', to: String(old.id) })
    await host.tick(600)
    const button = host.findAll({ type: 'Button' }).find((b) => /^Hold to go back/.test(String(b.props?.text)))
    expect(button?.props?.text).toBe(`Hold to go back to #${old.number}`)
    await hold(host, String(button?.props?.testTag))
    await host.tick(300)
    expect(w.cloud.writes.map((x) => x.path.split('/').slice(-2))).toEqual([[old.id, 'rollback']])
    // One that is really gone is said to be.
    host.dispose()
    w.cloud.writes = []
    Object.assign(old, { status: 'failed' })
  })
})

describe('the code that was asked for, and a person who left', () => {
  const problem = { from: NOW - MINUTE, to: NOW, says: 'tracker keeps restarting', deployment: null, worker: null }
  const bring = async () => {
    const w = withHands(worker(world(), { without: new Set() }), () => [])
    let done: () => void = () => {}
    w.more['iii-cloud::clone'] = () =>
      new Promise((yes) => {
        done = () => yes({ path: '/home/ana/work/courier' })
      })
    host = await app(w, {})
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(300)
    const inst = await host.mount('code', { env: 'cour-prod', reach: 'production', problem } as never)
    await host.tick(300)
    await host.press('bring')
    await host.tick(200)
    return { inst, done: () => done() }
  }
  const handed = () => called(host, 'iii-cloud::handoff').map((p) => [p.environment_id, p.reach])
  it('starts no agent, and says so', async () => {
    const { inst, done } = await bring()
    await host.unmount(inst)
    done()
    await host.tick(500)
    expect([handed(), said()]).toEqual([
      [],
      ['The code of acme/courier is in /home/ana/work/courier. No agent was started'],
    ])
  })
  it('starts one for who waited', async () => {
    const { done } = await bring()
    done()
    await host.tick(500)
    expect(handed()).toEqual([['cour-prod', 'production']])
  })
})
