import type { ComponentType } from 'react'
import {
  createKeptChoice,
  type EngineChoice,
  type Kept,
} from '@/lib/kept-choice'
import { readPartChoice } from '@/lib/part-entries'

/** A look of one part of the console: from the console itself, or a worker. */
export interface PartOffer {
  /** `ade:NAME` for the console's own, else `WORKER/ID`. */
  key: string
  title: string
  description?: string
  /** The script it came from; none for the console's own. */
  path?: string
  /** Names its code: another code, another revision. */
  revision?: string
  /** A small picture of it, for Settings. */
  Preview?: ComponentType
}

export interface PartView<T extends PartOffer> {
  offers: readonly T[]
  /** What the person chose for this part alone, on this engine; `null` while
   *  they chose nothing: then the style's counts, else the standard one. */
  choice: string | null
  /** What the chosen style wants here, if it says anything. */
  fromStyle: string | null
  /** What should be drawn, offered right now or not. */
  wanted: string
  /** What was asked for, by the person or their style, also where another one
   *  stands in for it. */
  asked: string
  /** Chosen elsewhere: drawn here once the person says so. */
  question?: T
  /** The engine didn't take the last choice made here. It counts in this
   *  browser, and goes up with the engine's next answer. */
  notStored?: true
}

/** What was asked for isn't what is drawn: not agreed to here, or not there. */
export const standsIn = ({ asked, wanted }: PartView<PartOffer>): boolean =>
  asked !== wanted

/** Whether Settings has something to choose, or to take back. */
export const hasPartRow = (view: PartView<PartOffer>): boolean =>
  view.offers.length > 1 ||
  standsIn(view) ||
  !view.offers.some((offer) => offer.key === view.wanted)

export interface PartKind<T extends PartOffer = PartOffer>
  extends EngineChoice<string> {
  /** Drawn while the wanted one can't be. */
  readonly standIn: string
  view(): PartView<T>
  subscribe(listener: () => void): () => void
  offer(part: T): () => void
  /** Rewrites the offers in place: new code of a worker's modules. */
  update(change: (part: T) => T): void
  /** The person's own choice, on this screen; `null` takes it back, and the
   *  part follows the style again. */
  choose(key: string | null): void
  /** What the chosen style wants here; `null` for nothing. */
  followStyle(key: string | null): void
  answer(yes: boolean): void
}

/** What this browser keeps beside the choice: which code of a worker's look
 *  the person agreed to here. */
interface Agreed {
  /** The worker's look drawn here now: new code of it is no question. */
  inUse: string | null
  yes: Record<string, string>
  no: string[]
}
type KeptPart = Kept<string> & Agreed

const agreements: {
  none: Agreed
  read: (raw: Record<string, unknown>) => Agreed
} = {
  none: { inUse: null, yes: {}, no: [] },
  read: ({ inUse, yes, no }) => ({
    inUse: readPartChoice(inUse),
    yes: Object.fromEntries(
      Object.entries(yes ?? {}).filter(
        (entry): entry is [string, string] => typeof entry[1] === 'string',
      ),
    ),
    no: Array.isArray(no) ? no.filter((key) => readPartChoice(key)) : [],
  }),
}
const isOwn = (key: string) => key.startsWith('ade:')

/**
 * One kind of part: who offers a look, which one is chosen, and which one may
 * be drawn here. The console offers its own as a worker does, before any
 * worker's script runs, so they come first. The choice follows the person
 * through the engine; everything else is this browser's.
 */
export function createPartKind<T extends PartOffer>({
  entry,
  standard,
  standIn = standard,
  plain = false,
  keptBefore,
  onChoose,
}: {
  entry: string
  /** Drawn while nothing was chosen. */
  standard: string
  standIn?: string
  /** Its looks are values and bring no code: nobody has to agree to one that
   *  was chosen elsewhere. */
  plain?: boolean
  /** A choice this browser made before it had an entry, or `null`. It goes up
   *  where the engine has none yet. */
  keptBefore?: () => string | null
  /** Before a choice of the person's counts, wherever it was made. */
  onChoose?: (key: string, before: string) => void
}): PartKind<T> {
  /** Every registration, the newest last: it wins for its name, and the one
   *  before it is back when a reload that brought it fails. */
  let registrations: readonly { token: object; part: T }[] = []
  let fromStyle: string | null = null
  let current: PartView<T>
  const store = createKeptChoice<string, Agreed>({
    entry,
    storageKey: `iii-part:${entry}`,
    read: readPartChoice,
    more: agreements,
    keptBefore,
    changed: (told) => settle(told),
  })

  /** Works out what is drawn. The one place that decides it. Told of another
   *  tab's word it only reads: two tabs with different code of one look would
   *  answer each other for ever. */
  const settle = ({ writes = true } = {}) => {
    const offers = [
      ...new Map(registrations.map(({ part }) => [part.key, part])).values(),
    ]
    const before = store.kept()
    const wanted = before.choice ?? fromStyle ?? standard
    // In use only as long as it is the one wanted. Coming back to it later
    // looks at its code again.
    let now: KeptPart = {
      ...before,
      inUse: before.inUse === wanted ? wanted : null,
    }
    const part = offers.find((offer) => offer.key === wanted)
    let view: PartView<T> = {
      offers,
      choice: now.choice,
      fromStyle,
      wanted,
      asked: wanted,
    }
    if (store.isNotStored()) view.notStored = true
    if (plain || isOwn(wanted)) {
      if (!part) view = { ...view, wanted: standIn }
    } else {
      const agreed = now.yes[wanted]
      const revision = part?.revision ?? ''
      if (agreed !== undefined && (!part || now.inUse === wanted)) {
        // Its new code is loaded as any page's is.
        if (part && agreed !== revision)
          now = { ...now, yes: { ...now.yes, [wanted]: revision } }
      } else if (agreed !== undefined && agreed === revision) {
        now = { ...now, inUse: wanted }
      } else {
        view = {
          ...view,
          wanted: standIn,
          question: now.no.includes(wanted) ? undefined : part,
        }
      }
    }
    if (writes && (now.inUse !== before.inUse || now.yes !== before.yes))
      store.keep(now)
    current = view
    store.tell()
  }

  /** The person said so here: to the code as it is now. */
  const agree = (now: KeptPart, key: string): KeptPart => ({
    ...now,
    inUse: key,
    no: now.no.filter((other) => other !== key),
    yes: isOwn(key)
      ? now.yes
      : {
          ...now.yes,
          [key]:
            current.offers.find((offer) => offer.key === key)?.revision ?? '',
        },
  })

  settle()
  return {
    entry,
    standIn,
    view: () => current,
    subscribe: store.subscribe,
    offer(part) {
      const token = {}
      registrations = [...registrations, { token, part }]
      settle()
      return () => {
        registrations = registrations.filter((entry) => entry.token !== token)
        settle()
      }
    },
    update(change) {
      registrations = registrations.map(({ token, part }) => ({
        token,
        part: change(part),
      }))
      settle()
    },
    choose(key) {
      if (key !== null) onChoose?.(key, current.wanted)
      const now = store.kept()
      store.choose({
        ...(key === null ? now : agree(now, key)),
        choice: key,
      })
    },
    followStyle(key) {
      if (key === fromStyle) return
      fromStyle = key
      settle()
    },
    answer(yes) {
      const key = current.question?.key
      if (!key) return
      if (yes) onChoose?.(key, current.wanted)
      const now = store.kept()
      store.keep(yes ? agree(now, key) : { ...now, no: [...now.no, key] })
      settle()
    },
    receive: store.receive,
    storeWith: store.storeWith,
  }
}
