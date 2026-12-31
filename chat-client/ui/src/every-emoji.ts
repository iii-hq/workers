/** Every emoji, which the worker knows: asked for once, by the first who needs more than the usual ones. */

import { useEffect, useSyncExternalStore } from 'react'
import type { EmojiGroup } from './api'
import { FEW, type Known, knowing } from './emoji'
import type { ChatModel } from './model'

let known = FEW
let asked = false
const listeners = new Set<() => void>()

async function ask(model: ChatModel): Promise<void> {
  if (asked) return
  asked = true
  try {
    known = knowing((await model.call<{ groups: EmojiGroup[] }>('emoji::all')).groups)
    for (const listener of listeners) listener()
  } catch {
    // The usual ones are here, and the next who needs them asks again.
    asked = false
  }
}

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** The emoji that are known now. `wanted`: somebody looks for one, and the others are asked for. */
export function useEmoji(model: ChatModel, wanted: boolean): Known {
  const now = useSyncExternalStore(subscribe, () => known)
  useEffect(() => {
    if (wanted) void ask(model)
  }, [model, wanted])
  return now
}
