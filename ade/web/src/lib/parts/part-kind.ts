import type { ComponentType } from 'react'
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
}

/** What was asked for isn't what is drawn: not agreed to here, or not there. */
export const standsIn = ({ asked, wanted }: PartView<PartOffer>): boolean =>
  asked !== wanted

/** Whether Settings has something to choose, or to take back. */
export const hasPartRow = (view: PartView<PartOffer>): boolean =>
  view.offers.length > 1 ||
  standsIn(view) ||
  !view.offers.some((offer) => offer.key === view.wanted)

export interface PartKind<T extends PartOffer = PartOffer> {
  /** Its entry in `configuration`. */
  readonly entry: string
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
  /** What the engine has. A choice made here that it hasn't got goes up. */
  receive(value: unknown): void
  /** Where a choice is stored besides this browser. */
  storeWith(save: ((value: string | null) => Promise<void>) | undefined): void
}

/** What this browser keeps: a copy of the choice for the first paint, and
 *  which code of a worker's look the person agreed to here. */
interface Kept {
  choice: string | null
  /** The engine has it. */
  sent: boolean
  /** The engine has answered here before. */
  met: boolean
  /** The worker's look drawn here now: new code of it is no question. */
  inUse: string | null
  yes: Record<string, string>
  no: string[]
}

const NOTHING: Kept = {
  choice: null,
  sent: true,
  met: false,
  inUse: null,
  yes: {},
  no: [],
}
const isOwn = (key: string) => key.startsWith('ade:')

function readKept(raw: string | null): Kept {
  try {
    const { choice, sent, met, inUse, yes, no } = JSON.parse(raw ?? '{}')
    return {
      choice: readPartChoice(choice),
      sent: sent !== false,
      met: met === true,
      inUse: readPartChoice(inUse),
      yes: Object.fromEntries(
        Object.entries(yes ?? {}).filter(
          (entry): entry is [string, string] => typeof entry[1] === 'string',
        ),
      ),
      no: Array.isArray(no) ? no.filter((key) => readPartChoice(key)) : [],
    }
  } catch {
    return NOTHING
  }
}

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
  const storageKey = `iii-part:${entry}`
  const listeners = new Set<() => void>()
  /** Every registration, the newest last: it wins for its name, and the one
   *  before it is back when a reload that brought it fails. */
  let registrations: readonly { token: object; part: T }[] = []
  /** Kept for this visit alone, where the browser stores nothing. */
  let unsaved: Kept | undefined
  let save: ((value: string | null) => Promise<void>) | undefined
  let saving = false
  /** Chosen on this visit and not stored yet: no older word replaces it. */
  let chosenNow = false
  let fromStyle: string | null = null
  let current: PartView<T>

  const kept = (): Kept => {
    if (unsaved) return unsaved
    try {
      const raw = localStorage.getItem(storageKey)
      const older = raw === null ? (keptBefore?.() ?? null) : null
      if (older !== null) return { ...NOTHING, choice: older, sent: false }
      return readKept(raw)
    } catch {
      return NOTHING
    }
  }
  const keep = (next: Kept) => {
    try {
      localStorage.setItem(storageKey, JSON.stringify(next))
      unsaved = undefined
    } catch {
      unsaved = next
    }
  }

  /** Works out what is drawn. The one place that decides it. Told of another
   *  tab's word it only reads: two tabs with different code of one look would
   *  answer each other for ever. */
  const settle = ({ writes = true } = {}) => {
    const offers = [
      ...new Map(registrations.map(({ part }) => [part.key, part])).values(),
    ]
    const before = kept()
    const wanted = before.choice ?? fromStyle ?? standard
    // In use only as long as it is the one wanted. Coming back to it later
    // looks at its code again.
    let now: Kept = {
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
      keep(now)
    current = view
    for (const listener of [...listeners]) listener()
  }

  /** The person said so here: to the code as it is now. */
  const agree = (now: Kept, key: string): Kept => ({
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

  const onStorage = (event: StorageEvent) => {
    if (event.key !== storageKey && event.key !== null) return
    // Another tab could write: what it kept counts.
    unsaved = undefined
    settle({ writes: false })
  }

  /** One at a time, so the engine ends up with the choice made last. */
  const store = () => {
    const { choice, sent } = kept()
    if (!save || saving || sent) return
    saving = true
    save(choice)
      .then(
        () => {
          const now = kept()
          if (now.choice !== choice) return
          chosenNow = false
          keep({ ...now, sent: true })
        },
        // It counts here, and goes up with the engine's next answer.
        (error) => console.error(`[console] ${entry} wasn't stored`, error),
      )
      .finally(() => {
        saving = false
        // Another one was chosen meanwhile, here or in another tab, whose save
        // may have come first: it goes up after this one.
        const now = kept()
        if (now.choice === choice || (now.choice === null && now.sent)) return
        keep({ ...now, sent: false })
        store()
      })
  }

  settle()
  return {
    entry,
    standIn,
    view: () => current,
    subscribe(listener) {
      // A style listens while the modules load, where there may be no window.
      const page = typeof window === 'undefined' ? undefined : window
      if (listeners.size === 0) page?.addEventListener('storage', onStorage)
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
        if (listeners.size === 0)
          page?.removeEventListener('storage', onStorage)
      }
    },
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
      const now = kept()
      chosenNow = true
      keep({
        ...(key === null ? now : agree(now, key)),
        choice: key,
        sent: false,
      })
      settle()
      store()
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
      const now = kept()
      keep(yes ? agree(now, key) : { ...now, no: [...now.no, key] })
      settle()
    },
    receive(value) {
      if (saving) return
      const now = kept()
      const choice = readPartChoice(value)
      // Chosen here while the engine was away: that is the newer one. A browser
      // that meets the engine for the first time follows what is there, unless
      // the person chose on this very visit.
      const newer = now.met || chosenNow || choice === null
      if (!now.sent && choice !== now.choice && newer) {
        if (!now.met) keep({ ...now, met: true })
        return store()
      }
      if (choice === now.choice && now.sent && now.met) return
      chosenNow = false
      keep({ ...now, choice, sent: true, met: true })
      settle()
    },
    storeWith(next) {
      save = next
    },
  }
}
