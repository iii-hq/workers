import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, expect, it } from 'vitest'
import { app, calm, DESKTOP, FOLD, PHONE, words } from './fake'
import { world } from './world'

let host: TestHost
afterEach(() => host?.dispose())

for (const [name, env] of Object.entries({ PHONE, FOLD, DESKTOP })) {
  it(`draws every page on a ${name.toLowerCase()}`, async () => {
    host = await app(world(), { env })
    for (const [page, params] of [
      ['root', {}],
      ['search', {}],
      ['shelf', { project: 'acme/shop' }],
      ['canvas', { id: 'checkout' }],
      ['rounds', { id: 'checkout' }],
      ['round', { id: 'checkout', round: 4 }],
    ] as const) {
      await host.mount(page, params)
      await host.tick(500)
      process.stderr.write(`${name} ${page}: ${words(host).slice(0, 80).join(' | ')}\n`)
      calm(host)
    }
    expect(host.deck.length).toBeGreaterThan(0)
  })
}
