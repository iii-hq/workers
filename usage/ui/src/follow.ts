/**
 * Keeps the plan limits as the harness knows them while the page is open: read once, and
 * again on each `harness::accounts::on-changed` and after a lost connection. One reading at
 * a time, so a late answer never covers a newer one. Only "Read now" asks the providers.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorCode } from '@iii-dev/console-ui/format'
import { type Family, familiesOf, keepMissed, withReadings } from './limits'

export interface Limits {
  /** Null: the harness hasn't said yet. */
  families: Family[] | null
  /** The list didn't come, the last time it was read. */
  unlisted: boolean
  /** The last "Read now" didn't come. */
  unread: boolean
  reading: boolean
}

export const NOTHING_YET: Limits = { families: null, unlisted: false, unread: false, reading: false }

/** `tell` has every new state, until `stop`. */
export function followLimits(iii: ExtensionIii, tell: (limits: Limits) => void) {
  // The page can be open twice in one tab.
  const name = `iii::usage_ui_accounts_changed_${Math.random().toString(36).slice(2, 10)}`
  let limits = NOTHING_YET
  let over = false
  let busy = false
  // What is still to do. One reading of the list stands for all changes before it.
  let changed = true
  let pressed = false

  const set = (more: Partial<Limits>) => {
    if (over) return
    limits = { ...limits, ...more }
    tell(limits)
  }

  const look = async () => {
    changed = false
    try {
      const next = familiesOf(await iii.call('harness::accounts::list', {}))
      set({ families: keepMissed(limits.families ?? [], next), unlisted: false })
    } catch (why) {
      // Without a harness there are no accounts, and so nothing to say about them.
      if (errorCode(why)?.toLowerCase() !== 'function_not_found') set({ unlisted: true })
      throw why
    }
  }

  const ask = async () => {
    pressed = false
    try {
      await look()
    } catch {
      // The next list that comes takes the word back.
      set({ unlisted: true, unread: false, reading: false })
      return
    }
    try {
      const answer = await iii.call('harness::accounts::usage::read', { refresh: true })
      set({ families: withReadings(limits.families ?? [], answer), unread: false, reading: false })
    } catch {
      set({ unread: true, reading: false })
    }
  }

  const work = async () => {
    if (busy) return
    busy = true
    while (!over && (pressed || changed)) await (pressed ? ask() : look().catch(() => {}))
    busy = false
  }

  const change = () => {
    changed = true
    void work()
  }

  // A second press while the first is on its way is none. A list read by itself doesn't count.
  const readNow = () => {
    if (limits.reading) return
    pressed = true
    set({ reading: true })
    void work()
  }

  const offs = [
    iii.on(name, change),
    iii.observe('harness::accounts::on-changed', `${name}::${iii.browserId}`),
    iii.addConnectionStateListener((state) => {
      if (state === 'connected') change()
    }),
  ]
  void work()

  const stop = () => {
    over = true
    for (const off of offs.reverse()) off()
  }
  return { readNow, stop }
}
