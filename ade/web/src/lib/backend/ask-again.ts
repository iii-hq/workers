/**
 * Asks the engine for things on screen, each by a key: one call at a time for
 * a key, and after a failed one another, ever more slowly, while anybody
 * listens. The worker may only be starting again.
 */
const AGAIN_MS = 2_000
const AGAIN_MAX_MS = 60_000

export interface Asker {
  /** Called after every answer. */
  subscribe: (listener: () => void) => () => void
  /** `call` asks and keeps the answer; it does nothing while one is on its way. */
  ask: (key: string, call: () => Promise<void>) => Promise<void>
  /** Tests: forget what is on its way. */
  reset: () => void
}

export function createAsker(): Asker {
  const asked = new Set<string>()
  /** Waits before asking again after a failed call. */
  const waits = new Set<ReturnType<typeof setTimeout>>()
  const listeners = new Set<() => void>()

  async function ask(
    key: string,
    call: () => Promise<void>,
    failed = 0,
  ): Promise<void> {
    if (asked.has(key)) return
    asked.add(key)
    try {
      await call()
      asked.delete(key)
      for (const listener of listeners) listener()
    } catch {
      const wait = setTimeout(
        () => {
          waits.delete(wait)
          asked.delete(key)
          if (listeners.size > 0) void ask(key, call, failed + 1)
        },
        Math.min(AGAIN_MS * 2 ** failed, AGAIN_MAX_MS),
      )
      waits.add(wait)
    }
  }

  return {
    subscribe: (listener) => {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    ask: (key, call) => ask(key, call),
    reset: () => {
      asked.clear()
      for (const wait of waits) clearTimeout(wait)
      waits.clear()
    },
  }
}
