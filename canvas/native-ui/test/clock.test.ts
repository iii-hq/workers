/** A step that is too long is stopped by what it does, not by how busy the machine is. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, expect, it } from 'vitest'
import { LOOK } from './clock'
import { app, DESKTOP } from './fake'
import { large, only } from './world'

let host: TestHost | undefined
afterEach(() => host?.dispose())

it('stands still while the machine does something else', () => {
  const before = Date.now()
  const start = performance.now()
  while (performance.now() - start < 20);
  expect(Date.now() - before).toBe(LOOK)
})

it('has the phone’s 250 ms for a step, whatever CI multiplies them by', async () => {
  host = await app(only(large(10)), { env: DESKTOP })
  expect(host.stepBudgetMs).toBe(250)
})

it('stops a step that does too much', async () => {
  host = await app(only(large(6000)), { env: DESKTOP })
  await expect(host.mount('canvas', { id: 'large' } as never)).rejects.toThrow(/ran for more than 250 ms/)
})
