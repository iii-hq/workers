/** A page that goes, changes or breaks while something is on its way: what became of it is told all the same. */

import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { buildNativeUi } from '@iii-dev/native-ui/build'
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { farm, giveComputers } from './computers'
import { app, called, hold, type Worker, worker } from './fake'
import { hand, mended, withHands } from './hands'
import { giveInside, inside, SECRET } from './inside'
import { type Json, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  const all = JSON.stringify([host.tree(), host.toasts, host.logs])
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
  expect(all).not.toContain(SECRET)
})
const WRITE = 'iii-cloud::api::write'
const said = () => host.toasts.map((t) => t.text)
const open = async (w: Worker, page: string, params: Json) => {
  host = await app(w, {})
  const inst = await host.mount(page, params as never)
  await host.tick(500)
  return inst
}
/** Its answer comes when it is let go. */
function late(w: Worker, fn: string): () => void {
  const was = w.more[fn]
  let go = () => {}
  w.more[fn] = (p, h) =>
    new Promise<Json>((yes, no) => {
      go = () => {
        try {
          yes(was(p, h) as Json)
        } catch (e) {
          no(e)
        }
      }
    })
  return () => go()
}

describe('a value that was typed', () => {
  const NAME = 'CHAT_WEBHOOK_SECRET'
  const type = async (text: string) => {
    await host.press(`type:${NAME}`)
    await host.tick(100)
    await host.type(`field:${NAME}`, text)
    await host.tick(100)
  }
  const waits = () =>
    open(giveInside(worker(world()), inside()), 'deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' })
  it('breaks nothing as its page becomes the new version’s', async () => {
    await waits()
    await type(SECRET)
    await hold(host, `set:${NAME}`)
    await host.tick(2500)
    await hold(host, 'send:dep-supp-prod-88')
    await host.tick(2000)
    expect(said().at(-1)).toMatch(/It goes up as #89$/)
    expect(host.logs.filter((l) => l.level === 'error')).toEqual([])
  })
  it('is gone with its page, and breaks nothing as that goes', async () => {
    const inst = await waits()
    await type(SECRET)
    await host.unmount(inst)
    await host.mount('deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' })
    await host.tick(500)
    expect(host.findAll(`field:${NAME}`)).toEqual([])
    expect(called(host, WRITE)).toEqual([])
  })
})

describe('an answer that comes after the person left', () => {
  it('says that an agent wasn’t let go further', async () => {
    const w = withHands(worker(mended()), () => [hand({ reach: 'prepare' })])
    w.more['iii-cloud::handoff::reach'] = () => {
      throw new HostError('PERSON_ONLY', 'Only a person lets it.')
    }
    const go = late(w, 'iii-cloud::handoff::reach')
    const inst = await open(w, 'agent', { id: 'hand-courier-7c1e' })
    await host.press('reach')
    await hold(host, 'reach:production')
    await host.unmount(inst)
    go()
    await host.tick(200)
    expect(said()).toEqual([
      'courier production: It goes as far as before: The iii-cloud worker can’t tell that it was you, so try it in an updated iii app.',
    ])
  })
  it('says that a computer isn’t made', async () => {
    const w = giveComputers(worker(world()), farm())
    w.cloud.refused['/computers'] = { status: 409, code: 'CONFLICT', message: 'A deploy needs the room.' }
    const go = late(w, WRITE)
    const inst = await open(w, 'computer-new', { team: 'team-acme' })
    await host.type('name', 'other')
    await host.press('make')
    await host.unmount(inst)
    go()
    await host.tick(200)
    expect(said()).toEqual(['other isn’t made: A deploy needs the room.'])
  })
  it('opens the new version also when the one that waited is over by then', async () => {
    const w = giveInside(worker(world()), inside())
    await open(w, 'values', { id: 'supp-prod' })
    await host.press('missing-one')
    await host.type('value-field', 'made-up-and-typed')
    await hold(host, 'give')
    await host.tick(300)
    const go = late(w, WRITE)
    await hold(host, 'send-again')
    // Read again before the answer: it doesn't wait any more, and its button is gone.
    w.cloud.deployments['supp-prod'][0].status = 'replaced'
    await host.emitObserved('iii-cloud::on-change', { kind: 'deployment' })
    await host.tick(3000)
    expect(host.findAll('send-again')).toEqual([])
    go()
    await host.tick(300)
    expect(host.deck.at(-1)).toMatchObject({ name: 'deploy', params: { env: 'supp-prod', id: 'dep-supp-prod-89' } })
  })
})

describe('a page that breaks', () => {
  it('neither stops what was asked nor what is told of it', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'iii-cloud-broken-'))
    try {
      const outfile = join(dir, 'broken.js')
      await buildNativeUi({ entry: join(import.meta.dirname, 'broken.tsx'), outfile, ns: 'iii-cloud', smoke: false })
      const w = worker(world())
      w.more[WRITE] = () => ({ status: 200, body: {} })
      host = await app(w, { bundle: readFileSync(outfile, 'utf8') })
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
    await host.mount('root')
    await host.press('press')
    await host.tick(100)
    expect(said()).toEqual(['a press is done'])
    // And it isn't on its way for ever.
    await hold(host, 'hold')
    await host.tick(100)
    expect(said()).toEqual(['a press is done', 'a hold is done'])
    expect(host.logs.filter((l) => l.level === 'error').length).toBeGreaterThan(1)
  })
})
