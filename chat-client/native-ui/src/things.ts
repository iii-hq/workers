/** What a message takes with it besides its words and its files, by the field: a question, and cards of other workers. */
import { createSignal, iii } from '@iii-dev/native-ui'
import type { Asking } from '../../ui/src/ask'
import { oneAtATime } from '../../ui/src/reads'
import type { Thing, ThingKind } from './api'
import { call } from './api'
import { opens } from './rows'
import { status } from './state'

export const MOST_THINGS = 5

interface Added {
  ask: Asking | null
  things: readonly Thing[]
}
const NOTHING: Added = { ask: null, things: [] }

const [all, setAll] = createSignal<ReadonlyMap<string, Added>>(new Map())
/** What stands in this field. It stays there when the person goes elsewhere, as their words do. */
export const addedIn = (key: string): Added => all().get(key) ?? NOTHING
export const change = (key: string, to: Partial<Added>) =>
  setAll((was) => new Map(was).set(key, { ...addedIn(key), ...to }))

/** False: there are as many as a message may have. */
export function addThing(key: string, thing: Thing): boolean {
  const { things } = addedIn(key)
  if (things.length >= MOST_THINGS) {
    iii.ui.toast(`A message has at most ${MOST_THINGS} cards.`, 'error')
    return false
  }
  change(key, { things: [...things, thing] })
  return true
}
export const dropThing = (key: string, thing: Thing) =>
  change(key, { things: addedIn(key).things.filter((t) => t !== thing) })

/** They go with a message: `back` puts them there once more when it could not go. */
export function takeAdded(key: string): Added & { back: () => void } {
  const now = addedIn(key)
  change(key, NOTHING)
  return {
    ...now,
    back: () => change(key, { ask: addedIn(key).ask ?? now.ask, things: [...now.things, ...addedIn(key).things] }),
  }
}

/** Another team, or none. */
export const forgetAdded = () => setAll(new Map())

/** What of the other workers of this engine a message can show. */
export const [kinds, setKinds] = createSignal<readonly ThingKind[]>([])
export const readKinds = oneAtATime(async () => {
  if (!status()?.can.things) {
    setKinds([])
    return
  }
  try {
    setKinds((await call<{ kinds: ThingKind[] }>('thing::kinds')).kinds)
  } catch {
    // What was known stays.
  }
})
export const hasTickets = () => kinds().some((k) => k.kind === 'ticket' && k.ready)

/** A press on a card. */
export function openThing(thing: Thing | undefined): void {
  if (!thing?.url) return
  if (opens(thing.url)) void iii.openUrl(thing.url)
  else iii.ui.toast("This can't be opened from here.")
}
