/** What stands side by side, on pages in every state, as wide as an iPhone, a larger one and a small iPad. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, expect, it } from 'vitest'
import { app, crowded, PHONE, type Worker } from './fake'
import type { Json } from './world'

let host: TestHost
afterEach(() => host.dispose())

const APPLE = { ...PHONE, platform: 'ios' } as const
const ROOMS = {
  390: APPLE,
  402: { ...APPLE, width: 402, height: 874 },
  744: { ...APPLE, windowClass: 'wide', width: 744, height: 1133 },
} as const
/**
 * Nothing takes all of the width beside something else, and what asks for the width of the page has it. Nothing is
 * pressed, so one app opens the pages one after the other: to start it takes four times as long as to open one. Not in
 * the scenes `alone`, where what an earlier page had read changes what a later one says.
 */
export const everyRoom = (
  scenes: Record<string, () => Worker>,
  pages: (scene: string) => [string, Json][],
  alone: readonly string[] = [],
) => {
  for (const [scene, make] of Object.entries(scenes))
    for (const [wide, env] of Object.entries(ROOMS))
      it(`leaves room for what is beside it: ${scene}, ${wide} wide`, async () => {
        const all: Record<string, string[]> = {}
        host = await app(make(), { env })
        for (const [i, [page, params]] of pages(scene).entries()) {
          if (i && alone.includes(scene)) {
            host.dispose()
            host = await app(make(), { env })
          }
          const inst = await host.mount(page, params as never)
          await host.tick(600)
          // The page is there, and not what was left of the one before it.
          expect(host.deck.map((c) => c.name)).toEqual([page])
          expect(host.tree(), page).toBeTruthy()
          for (const x of crowded(host)) all[x] = [...(all[x] ?? []), `${page} ${JSON.stringify(params)}`]
          await host.unmount(inst)
        }
        expect(all).toEqual({})
      })
}
