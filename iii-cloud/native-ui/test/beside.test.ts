/**
 * What stands side by side, on every page in every state, as wide as an iPhone, a larger one and a small iPad: nothing
 * takes all of the width beside something else. Seen on an iPhone, where a tab was as wide as a screen and a quarter.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, crowded, PHONE, type Worker } from './fake'
import { ALL, INSIDE, PAGES, SCENES } from './pages'
import type { Json } from './world'

let host: TestHost
afterEach(() => host.dispose())

const APPLE = { ...PHONE, platform: 'ios' } as const
const ROOMS = {
  390: APPLE,
  402: { ...APPLE, width: 402, height: 874 },
  744: { ...APPLE, windowClass: 'wide', width: 744, height: 1133 },
} as const
const every = (scenes: Record<string, () => Worker>, pages: [string, Json][]) => {
  for (const [scene, make] of Object.entries(scenes))
    for (const [wide, env] of Object.entries(ROOMS))
      it(`leaves room for what is beside it: ${scene}, ${wide} wide`, async () => {
        const all: Record<string, string[]> = {}
        for (const [i, [page, params]] of pages.entries()) {
          if (i) host.dispose()
          host = await app(make(), { env })
          await host.mount(page, params as never)
          await host.tick(600)
          for (const x of crowded(host)) all[x] = [...(all[x] ?? []), `${page} ${JSON.stringify(params)}`]
        }
        expect(all).toEqual({})
      })
}
describe('what is outside of an environment', () => every(SCENES, PAGES))
describe('what is inside of one', () => every(INSIDE, ALL))
