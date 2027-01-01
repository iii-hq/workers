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
  /** What the question was made of, and what was left in the field then. */
  from?: { text: string; left: string } | null
  things: readonly Thing[]
}
const NOTHING: Added = { ask: null, from: null, things: [] }

const [all, setAll] = createSignal<ReadonlyMap<string, Added>>(new Map())
/** What stands in this field. It stays there when the person goes elsewhere, as their words do. */
export const addedIn = (key: string): Added => all().get(key) ?? NOTHING
export function change(key: string, to: Partial<Added>): void {
  setAll((was) => new Map(was).set(key, { ...addedIn(key), ...to }))
  store()
}

/*
 * The worker keeps the words of a draft and nothing more. A question and cards wait on this device, as words do that
 * the worker does not have, so an app that is closed loses none.
 */
const KEY = 'added'
let team: string | undefined
function store() {
  const some = [...all()].filter(([, { ask, things }]) => ask || things.length > 0)
  void (some.length > 0 ? iii.storage.set(KEY, { team, some } as never) : iii.storage.remove(KEY)).catch(() => {})
}

/** What an app that was closed left of this team, once. Of another one nothing stays. */
export async function readAdded(): Promise<void> {
  const of = status()?.team?.id
  if (!of || team === of) return
  team = of
  const found = (await iii.storage.get(KEY).catch(() => null)) as { team?: string; some?: [string, Added][] } | null
  if (team !== of || !found) return
  if (found.team === of) setAll((now) => new Map([...(found.some ?? []), ...now]))
  else store()
}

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
    back: () => {
      const since = addedIn(key)
      change(key, { ...(since.ask ? {} : now), things: [...now.things, ...since.things] })
    },
  }
}

/** Another team, or none. */
export function forgetAdded(): void {
  team = undefined
  setAll(new Map())
  store()
}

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
