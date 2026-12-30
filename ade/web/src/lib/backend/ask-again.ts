/**
 * Asks the engine for things on screen, each by a key: one call at a time for
 * a key, and after one that failed or brought nothing another, ever more
 * slowly, while it is wanted. The worker may only be starting again.
 */
const AGAIN_MS = 2_000
const AGAIN_MAX_MS = 60_000

type Call = () => Promise<unknown>

export interface Asker {
  /** Called after every answer. */
  subscribe: (listener: () => void) => () => void
  /**
   * `call` asks and keeps the answer, or answers false when it wasn't in it.
   * It does nothing while one is on its way. `wanted`: while anybody listens,
   * unless told otherwise.
   */
  ask: (key: string, call: Call, wanted?: () => boolean) => Promise<void>
  /** Tests: forget what is on its way. */
  reset: () => void
}

export function createAsker(): Asker {
  const asked = new Set<string>()
  /** Waits before asking again. */
  const waits = new Set<ReturnType<typeof setTimeout>>()
  const listeners = new Set<() => void>()

  async function ask(
    key: string,
    call: Call,
    wanted = () => listeners.size > 0,
    before = 0,
  ): Promise<void> {
    if (asked.has(key)) return
    asked.add(key)
    let came = false
    try {
      came = (await call()) !== false
      for (const listener of listeners) listener()
    } catch {
      // As if it brought nothing.
    }
    if (came || !wanted()) {
      asked.delete(key)
      return
    }
    const wait = setTimeout(
      () => {
        waits.delete(wait)
        asked.delete(key)
        if (wanted()) void ask(key, call, wanted, before + 1)
      },
      Math.min(AGAIN_MS * 2 ** before, AGAIN_MAX_MS),
    )
    waits.add(wait)
  }

  return {
    subscribe: (listener) => {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    ask: (key, call, wanted) => ask(key, call, wanted),
    reset: () => {
      asked.clear()
      for (const wait of waits) clearTimeout(wait)
      waits.clear()
    },
  }
}
