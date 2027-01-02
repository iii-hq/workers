/**
 * Every emoji there is. They are many: the worker has them, and they are asked for when somebody looks for one. The
 * usual ones are in the app, so that something can be found also without them.
 */
import { createSignal, untrack } from '@iii-dev/native-ui'
import type { EmojiGroup } from '../../ui/src/api'
import { FEW, type Known, knowing } from '../../ui/src/emoji'
import { call } from './api'

export const [known, setKnown] = createSignal<Known>(FEW)
/** Whether all of them are here, on their way, or cannot be had now. */
export const [standing, setStanding] = createSignal<'few' | 'asked' | 'all' | 'missing'>('few')

/** Asks for all of them, once. After it failed it asks again. */
export async function askEmoji(): Promise<void> {
  // Not followed: an effect that asks would ask again each time that it failed.
  const now = untrack(standing)
  if (now === 'asked' || now === 'all') return
  setStanding('asked')
  try {
    setKnown(knowing((await call<{ groups: EmojiGroup[] }>('emoji::all')).groups))
    setStanding('all')
  } catch {
    setStanding('missing')
  }
}
