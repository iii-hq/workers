/** What this browser keeps of a choice that lives on the engine: a copy for
 *  the first paint, and for when the engine is away. */
export interface Kept<V> {
  /** `null` while nothing was chosen. */
  choice: V | null
  /** The engine has it. */
  sent: boolean
  /** The engine has answered here before. */
  met: boolean
}

export type ChoiceValue = string | number | boolean
type Save<V> = (value: V | null) => Promise<void>

/** The engine's side of a choice, for `EngineChoices`. */
export interface EngineChoice<V extends ChoiceValue = ChoiceValue> {
  /** Its entry in `configuration`. */
  readonly entry: string
  /** What the engine has. A choice made here that it hasn't got goes up. */
  receive(value: unknown): void
  /** Where a choice is stored besides this browser. */
  storeWith(save: Save<V> | undefined): void
}

/**
 * One choice of the person's that follows them through the engine: chosen
 * here it counts at once and goes up, chosen elsewhere it comes down, and
 * while the engine is away this browser's own copy counts. `More` is whatever
 * a kind of choice keeps beside it, in this browser alone.
 */
export function createKeptChoice<V extends ChoiceValue, More extends object>({
  entry,
  storageKey,
  read,
  more,
  keptBefore,
  replaced,
  changed,
}: {
  entry: string
  storageKey: string
  /** A value from anywhere, or `null` if it is none. */
  read: (value: unknown) => V | null
  more: { none: More; read: (raw: Record<string, unknown>) => More }
  /** A choice this browser made before it had an entry, or `null`. It goes up
   *  where the engine has none yet. */
  keptBefore?: () => V | null
  /** The engine's choice takes the place of the one here: what to keep beside
   *  it. `own` is this browser's own from before it first met the engine, if
   *  that was another one. */
  replaced?: (own: V | null) => Partial<More>
  /** Told of another tab's word it must only read: two tabs that each wrote
   *  an answer would go on for ever. */
  changed: (told: { writes: boolean }) => void
}) {
  type All = Kept<V> & More
  const nothing: All = { choice: null, sent: true, met: false, ...more.none }
  const listeners = new Set<() => void>()
  /** Kept for this visit alone, where the browser stores nothing. */
  let unsaved: All | undefined
  let save: Save<V> | undefined
  let saving = false
  /** Chosen on this visit and not stored yet: no older word replaces it. */
  let chosenNow = false
  let notStored = false

  const parse = (raw: string | null): All => {
    try {
      const value = JSON.parse(raw ?? '{}')
      return {
        choice: read(value.choice),
        sent: value.sent !== false,
        met: value.met === true,
        ...more.read(value),
      }
    } catch {
      return nothing
    }
  }
  const kept = (): All => {
    if (unsaved) return unsaved
    try {
      const raw = localStorage.getItem(storageKey)
      const older = raw === null ? (keptBefore?.() ?? null) : null
      if (older !== null) return { ...nothing, choice: older, sent: false }
      return parse(raw)
    } catch {
      return nothing
    }
  }
  const keep = (next: All) => {
    try {
      localStorage.setItem(storageKey, JSON.stringify(next))
      unsaved = undefined
    } catch {
      unsaved = next
    }
  }

  const say = (failed: boolean) => {
    if (failed === notStored) return
    notStored = failed
    changed({ writes: true })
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
          say(false)
        },
        (error) => {
          console.error(`[console] ${entry} wasn't stored`, error)
          say(true)
        },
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

  const onStorage = (event: StorageEvent) => {
    if (event.key !== storageKey && event.key !== null) return
    // Another tab could write: what it kept counts.
    unsaved = undefined
    changed({ writes: false })
  }

  return {
    kept,
    keep,
    /** The engine didn't take the last choice made here. It counts in this
     *  browser, and goes up with the engine's next answer. */
    isNotStored: () => notStored,
    choose(next: All) {
      chosenNow = true
      notStored = false
      keep({ ...next, sent: false })
      changed({ writes: true })
      store()
    },
    receive(value: unknown) {
      if (saving) return
      const now = kept()
      const choice = read(value)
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
      const own = now.met || choice === now.choice ? null : now.choice
      keep({ ...now, ...replaced?.(own), choice, sent: true, met: true })
      changed({ writes: true })
    },
    storeWith(next: Save<V> | undefined) {
      save = next
    },
    /** Hears of every change, another tab's too. */
    subscribe(listener: () => void) {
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
    tell() {
      for (const listener of [...listeners]) listener()
    },
  }
}
