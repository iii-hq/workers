/**
 * The bundle that ships, which leaves out the tags of what only shows something: everything else here runs on one with
 * all of them. This one is opened as a person does it, from Home to a hold.
 */
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { buildNativeUi } from '@iii-dev/native-ui/build'
import { beforeAll, expect, it } from 'vitest'
import { SHIPS } from '../bundle.mjs'
import { app, called, hold, read, worker } from './fake'
import { answerSaid, LOGS } from './logs'
import { type Json, world } from './world'

let bundle = ''
beforeAll(async () => {
  const dir = mkdtempSync(join(tmpdir(), 'iii-cloud-ships-'))
  try {
    const outfile = join(dir, 'native.js')
    const log = { info() {}, warn() {}, error() {} } as unknown as Console
    // Over its limit, it isn't built at all.
    await buildNativeUi({ entry: join(import.meta.dirname, '../src/app.tsx'), outfile, log, ...SHIPS })
    bundle = readFileSync(outfile, 'utf8')
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}, 60_000)

it('opens Home, an environment, its log and a widget, and goes back by a hold', async () => {
  const w = worker(world())
  w.without = new Set()
  w.more['iii-cloud::logs::said'] = (p) => answerSaid(p as Json)
  Object.assign(w.more, LOGS)
  const host = await app(w, { bundle })
  await host.mount('root')
  await host.tick(200)
  expect(read(host)).toContain('2 need you')
  // It is that bundle: what only shows something can't be found, what is pressed can.
  expect(host.findAll('headline')).toEqual([])

  await host.press('env:cour-prod')
  await host.tick(600)
  expect(host.deck[host.deck.length - 1].name).toBe('env')
  expect(read(host).join(' ')).toContain('#57')

  await host.mount('logs', { id: 'cour-prod' })
  await host.tick(600)
  expect(read(host).join(' ')).toContain('lines say 17 things')

  await host.mountWidget('needs', {}, { size: 'M', w: 352, h: 118 })
  await host.tick(600)
  await host.press('answer')
  await host.tick(600)
  expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'back', params: { env: 'cour-prod' } })

  expect(w.cloud.writes).toEqual([])
  await hold(host, 'hold-back')
  expect(called(host, 'iii-cloud::api::write').map((p) => p.path)).toEqual([
    '/teams/team-acme/environments/cour-prod/deployments/dep-cour-prod-56/rollback',
  ])
  expect([host.exceptions, host.violations]).toEqual([[], []])
  host.dispose()
})
