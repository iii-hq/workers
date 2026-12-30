import { chainByKey } from './chain-by-key'

type Metadata = Readonly<Record<string, unknown>> | undefined

interface SessionRecord {
  readonly session_id: string
  readonly metadata?: Metadata
}

interface Entry<Mark> {
  mark: Mark | undefined
  /** The time of the newest event about the session (the engine's clock). */
  heardAt: number
  /** When this tab learned it (`begin`'s count). */
  newsAt: number
}

/** What a call hands back: `error` when the engine isn't where it was asked to be. */
export interface MarkResult {
  error?: unknown
}

/**
 * One key of the sessions' metadata that only its own engine functions write
 * (a snooze, a chat group): what the engine says of each session, and over it
 * what this tab has asked for and not heard back about.
 *
 * Kept beside the conversations, because writing such a key leaves the
 * session's `updated_at` alone: a record can't tell which of two reads is
 * newer. Here an event counts by its time, and a read by whether anything was
 * heard since it began.
 */
export function createSessionMarks<Mark>({
  of,
  same,
  soon = (run) => run(),
}: {
  of: (metadata: Metadata) => Mark | undefined
  same: (a: Mark, b: Mark) => boolean
  /** When to tell of what events changed: together, as one change of a group
   *  is an event for each member. */
  soon?: (tell: () => void) => void
}) {
  const entries = new Map<string, Entry<Mark>>()
  const wishes = new Map<string, { by: symbol; mark: Mark | undefined }[]>()
  const listeners = new Set<() => void>()
  const inTurn = chainByKey()
  let clock = 0
  let version = 0

  const alike = (a: Mark | undefined, b: Mark | undefined) =>
    a === b || (a !== undefined && b !== undefined && same(a, b))
  const known = (id: string) => entries.get(id)?.mark
  const get = (id: string) => {
    const wish = wishes.get(id)?.at(-1)
    return wish ? wish.mark : known(id)
  }
  const tell = () => {
    version += 1
    for (const listener of listeners) listener()
  }
  /** Put what is known now; the same mark stays the same object. */
  const put = (id: string, mark: Mark | undefined, heardAt?: number) => {
    const before = entries.get(id)
    const changed = !alike(before?.mark, mark)
    clock += 1
    entries.set(id, {
      mark: changed ? mark : before?.mark,
      heardAt: heardAt ?? before?.heardAt ?? Number.NEGATIVE_INFINITY,
      newsAt: clock,
    })
    return changed
  }
  /** Take a read begun at `began`, but for what was heard of since. */
  const learn = (
    found: Iterable<[string, Mark | undefined]>,
    began: number,
  ) => {
    let changed = false
    for (const [id, mark] of found)
      if ((entries.get(id)?.newsAt ?? 0) <= began)
        changed = put(id, mark) || changed
    if (changed) tell()
  }

  return {
    subscribe(listener: () => void): () => void {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    getSnapshot: () => version,
    get,
    /** What the engine says, whatever this tab has asked for. */
    known,
    /** The sessions known to carry a mark. */
    marked: (): string[] =>
      [...entries].filter(([, e]) => e.mark !== undefined).map(([id]) => id),
    /** Every mark there is, with what this tab has asked for. */
    shown(): [string, Mark][] {
      const found: [string, Mark][] = []
      for (const id of new Set([...entries.keys(), ...wishes.keys()])) {
        const mark = get(id)
        if (mark !== undefined) found.push([id, mark])
      }
      return found
    },
    /** Whether anything was heard of the session since `began`. */
    newsSince: (id: string, began: number) =>
      (entries.get(id)?.newsAt ?? 0) > began,

    /** A read begins: hand what it answers to `read`, with this. */
    begin(): number {
      clock += 1
      return clock
    },
    read(sessions: readonly SessionRecord[], began: number): void {
      learn(
        sessions.map((s): [string, Mark | undefined] => [
          s.session_id,
          of(s.metadata),
        ]),
        began,
      )
    },
    learn,
    /**
     * An event of any device. `false`: two of the same time disagree, so only
     * the session itself can say.
     */
    heard(id: string, metadata: Metadata, at: number): boolean {
      const mark = of(metadata)
      const before = entries.get(id)
      if (before && at < before.heardAt) return true
      if (before && at === before.heardAt && !alike(before.mark, mark))
        return false
      if (put(id, mark, at)) soon(tell)
      return true
    },
    forget(id: string): void {
      if (entries.delete(id)) tell()
    },

    /**
     * Show `wanted` at once and ask the engine for it: calls with the same
     * `key` go one after the other, so an undo never overtakes what it takes
     * back, and the last wish counts. When a call fails it may have gone
     * through all the same, so `look` reads the sessions before it is reported.
     */
    ask(
      key: string,
      wanted: ReadonlyMap<string, Mark | undefined>,
      call: (began: number) => Promise<void>,
      look: () => Promise<void>,
      /** Whether the engine is where it was asked to be. */
      reached: (id: string) => boolean = (id) =>
        alike(known(id), wanted.get(id)),
    ): Promise<MarkResult> {
      const by = Symbol(key)
      for (const [id, mark] of wanted)
        wishes.set(id, [...(wishes.get(id) ?? []), { by, mark }])
      tell()
      return inTurn(key, async () => {
        const result: MarkResult = {}
        const ids = [...wanted.keys()]
        try {
          const began = clock
          await call(began)
          // Its own event can still be on its way behind an older one.
          if (!ids.every(reached)) await look().catch(() => undefined)
        } catch (error) {
          const read = await look().then(
            () => true,
            () => false,
          )
          // About no session at hand, nothing here says that it went through.
          if (!read || ids.length === 0 || !ids.every(reached))
            result.error = error
        }
        for (const id of ids) {
          const left = wishes.get(id)?.filter((wish) => wish.by !== by) ?? []
          if (left.length > 0) wishes.set(id, left)
          else wishes.delete(id)
        }
        tell()
        return result
      })
    },
  }
}

export type SessionMarks<Mark> = ReturnType<typeof createSessionMarks<Mark>>
