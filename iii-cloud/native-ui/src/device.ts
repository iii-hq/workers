/**
 * What this device says of itself when it hands something over and when it gives production: a random text of its own.
 * The worker keeps a hash of it and tells the person whether both came from the same device; it lets nobody in and
 * refuses nobody (`src/device.rs`). Where it can't be kept nothing is said, and nothing fails for it.
 */

import { iii } from '@iii-dev/native-ui'
import { str } from './model/api'

const KEPT = 'device'
/** Nobody who holds a button waits for it. */
const PATIENCE = 1500

const random = (): string =>
  Array.from({ length: 32 }, () =>
    Math.floor(Math.random() * 256)
      .toString(16)
      .padStart(2, '0'),
  ).join('')

let mine: Promise<string | null> | null = null
async function find(): Promise<string | null> {
  try {
    const had = str(await iii.storage.get(KEPT))
    if (had) return had
    const made = random()
    await iii.storage.set(KEPT, made)
    return made
  } catch {
    // The next time asks again: said once and then lost, it would make a stranger of the person's own device.
    mine = null
    return null
  }
}

/** What goes with the call. */
export async function thisDevice(): Promise<{ device?: string }> {
  mine ??= find()
  const late = new Promise<null>((done) => setTimeout(() => done(null), PATIENCE))
  const device = await Promise.race([mine, late])
  return device ? { device } : {}
}
