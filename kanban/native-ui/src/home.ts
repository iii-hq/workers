/**
 * What the widgets on Home stand on: the pages' own answers (pulse.ts), kept without hurry while Home is seen. All the
 * widgets hear the bus once, and those about the same project read it once.
 */

import { type Accessor, createEffect, createMemo, createSignal, iii, onCleanup, untrack } from '@iii-dev/native-ui'
import { type ChangeEvent, kanban, listen, PLAN_EVENT } from './api'
import type { Overview } from './overview'
import type { When } from './progress'
import { daysOf, hold, known, NOT_FOUND, reader } from './pulse'
import { agents, loadAgents, now, OFFLINE, online, readable, setNow } from './state'

/** Agents write their plans as they go: between two reads of the same thing there is this, at least. */
const CALM = 5_000
/** After an event, for the others of its burst. */
const BURST = 1_000
/** With no news it is read again after this: the dates go by, and an event may have been lost. */
const OLD = 5 * 60_000
/** What failed is asked again after this. */
const MINUTE = 60_000

interface Keeper {
  read(): Promise<void>
  soon(): void
  /** When it was last read here. */
  at: number
  failed: Accessor<string | null>
}
const keepers = new Map<string, Keeper>()
/** The ones a widget that is seen needs, by how many. */
const seen = new Map<string, number>()

function keeperOf(key: string): Keeper {
  const there = keepers.get(key)
  if (there) return there
  const [failed, setFailed] = createSignal<string | null>(null)
  const { read, soon } = reader(
    () => key,
    () => {
      it.at = Date.now()
      setFailed(null)
    },
    (err) => setFailed(readable(err)),
    () => Math.max(BURST, it.at + CALM - Date.now()),
  )
  const it: Keeper = { read, soon, at: 0, failed }
  keepers.set(key, it)
  return it
}

/** The archived projects by id, once a widget is about one project or one milestone: an answer for all leaves them out. */
const [archived, setArchived] = createSignal<ReadonlyMap<string, string> | null>(null)
let shelf = 0
/** When they were asked for last; 0: not yet, or nobody answered. */
let shelfAt = 0
let wanted = false
const readArchived = async (): Promise<void> => {
  const mine = ++shelf
  shelfAt = Date.now()
  try {
    const all = await kanban.projects('local')
    if (mine === shelf) setArchived(new Map(all.filter((p) => p.archived).map((p) => [p.id, p.name])))
  } catch {
    // Nothing is said of it: it is asked again within the minute.
    if (mine === shelf) shelfAt = 0
  }
}
/** The name of a project that is archived; null: it isn't, or nobody knows yet. */
export function useArchived(idOf: () => string | null): Accessor<string | null> {
  const id = createMemo(idOf)
  createEffect(() => {
    if (!id() || !iii.env.visible || !online()) return
    wanted = true
    // Seen again, or online again: one may have been brought back meanwhile.
    if (Date.now() - shelfAt >= CALM) void readArchived()
  })
  return () => archived()?.get(id() ?? '') ?? null
}

/** Where a milestone that no answer has is: its project, `null` when it is gone, or why nobody knows. Undefined while it is asked. */
export function useProjectOf(milestoneOf: () => string | null) {
  const milestone = createMemo(milestoneOf)
  const [said, setSaid] = createSignal<{ project: string | null; why?: string } | undefined>()
  createEffect(() => {
    const id = milestone()
    setSaid(undefined)
    if (id === null || !iii.env.visible || !online()) return
    // What is asked here is over once it is another milestone's turn, or the same one's again.
    let live = true
    let again: number | undefined
    const ask = async (): Promise<void> => {
      try {
        const project = await kanban.projectOfMilestone(id)
        if (live) setSaid({ project })
      } catch (err) {
        if (!live) return
        const why = readable(err)
        if (/^milestone not found\b/.test(why)) return void setSaid({ project: null })
        setSaid({ project: null, why })
        again = setTimeout(() => void ask(), MINUTE)
      }
    }
    void ask()
    onCleanup(() => {
      live = false
      clearTimeout(again)
    })
  })
  return said
}

let stop: (() => void) | undefined
/** From the first widget that is seen to the last. */
function hear(): () => void {
  // Without them the widgets say the agents' ids. Not followed: what is heard doesn't begin again as they come.
  if (!untrack(agents).length) void loadAgents()
  const news = (event?: ChangeEvent) => {
    // The widgets are about this machine's board.
    if (event?.board === 'team') return
    if (event?.event === PLAN_EVENT && wanted) void readArchived()
    for (const key of seen.keys()) keepers.get(key)?.soon()
  }
  const off = listen(news, () => news())
  const tick = setInterval(() => {
    setNow(Date.now())
    if (wanted && Date.now() - shelfAt >= OLD) void readArchived()
    for (const key of seen.keys()) {
      const k = keepers.get(key)
      if (k && (k.failed() || Date.now() - k.at >= OLD)) void k.read()
    }
  }, MINUTE)
  return () => {
    off()
    clearInterval(tick)
  }
}

function follow(key: string): () => void {
  const release = hold(key)
  seen.set(key, (seen.get(key) ?? 0) + 1)
  stop ??= hear()
  const k = keeperOf(key)
  if (Date.now() - k.at >= CALM) {
    setNow(Date.now())
    // Of two widgets about the same thing the second one waits for the first one's.
    k.at = Date.now()
    void k.read()
  }
  return () => {
    release()
    const n = (seen.get(key) ?? 1) - 1
    if (n) seen.set(key, n)
    else seen.delete(key)
    if (seen.size) return
    stop?.()
    stop = undefined
  }
}

export interface Seen {
  answer: Accessor<Overview | undefined>
  when: Accessor<When>
  /** Why there is nothing to show; null while it is read. */
  why: Accessor<string | null>
  /** What is shown is from this moment, and can't be read now; null while it can. */
  since: Accessor<number | null>
  /** It is about a project that isn't there any more. */
  gone: Accessor<boolean>
  /** The name of its project, put away: what it shows would not change any more. */
  archived?: Accessor<string | null>
}

/** Follows what is known of a project, or of all of them (`''`), while Home is seen; null: of nothing. */
export function useOverview(keyOf: () => string | null): Seen {
  const key = createMemo(keyOf)
  createEffect(() => {
    const k = key()
    if (k !== null && iii.env.visible && online()) onCleanup(follow(k))
  })
  const failed = () => {
    const k = key()
    return k === null ? null : keeperOf(k).failed()
  }
  const gone = createMemo(() => NOT_FOUND.test(failed() ?? ''))
  const answer = createMemo(() => {
    const k = key()
    return k === null || gone() ? undefined : known(k)
  })
  return {
    answer,
    when: daysOf(() => {
      const o = answer()
      return o && { offsets: o.offsets, now: Math.max(o.now, now()) }
    }),
    why: () => (online() ? failed() : OFFLINE),
    since: () => (failed() || !online() ? (answer()?.now ?? null) : null),
    gone,
  }
}
