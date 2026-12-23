/** A phone on its side, and every other size a page is turned into while somebody uses it. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, DESK, FOLD, TURNED, tagged, worker } from './fake'
import { giveInside, inside } from './inside'
import { world } from './world'

let host: TestHost
afterEach(() => host.dispose())
const there = (tag: string) => host.findAll(tag).length > 0
async function open(page: string, params = {}, env: object = TURNED) {
  host = await app(giveInside(worker(world()), inside()), { env })
  await host.mount(page, { id: 'cour-prod', ...params })
  await host.tick(400)
}

describe('a phone on its side', () => {
  it('is a phone, with its tabs in the bar', async () => {
    await open('env')
    // A desk has the side, a fold a wide bar over two columns: neither is here.
    expect(there('tabs-scroll')).toBe(false)
    expect(host.prop('tabs', 'compact')).toBe(true)
    expect(tagged(host, 'tree')).toEqual([])
    host.dispose()
    await open('env', {}, { windowClass: 'compact', width: 390, height: 844 })
    expect(there('tabs-scroll')).toBe(true)
  })
  it('is told from a fold and a desk by its height, where the app says one', async () => {
    for (const [env, size] of [
      [TURNED, 28],
      [{ ...TURNED, width: 1200 }, 28],
      [FOLD, 26],
      [DESK, 26],
      // An older app says none.
      [{ ...TURNED, height: 0 }, 26],
    ] as const) {
      await open('env', {}, env)
      expect(host.prop('trouble', 'size'), JSON.stringify(env)).toBe(size)
      host.dispose()
    }
    await open('env')
  })
})
