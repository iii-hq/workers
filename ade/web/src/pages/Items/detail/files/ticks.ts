// From T3 Code (MIT), see ade/NOTICE.

export interface Ticks {
  /** What was pressed and isn't in the answer yet, by path. */
  read: () => ReadonlyMap<string, boolean>
  subscribe: (listener: () => void) => () => void
  press: (
    path: string,
    viewed: boolean,
    send: (viewed: boolean) => Promise<unknown>,
  ) => void
}

/**
 * Presses on the "Viewed" boxes. One write at a time for each file, and the
 * last press wins: two at once could reach the service in the wrong order.
 */
export function createTicks({
  done,
  failed,
}: {
  /** The service has it: write it into the answer, which then counts. */
  done: (path: string, viewed: boolean) => void
  failed: (path: string, error: unknown) => void
}): Ticks {
  let pressed: ReadonlyMap<string, boolean> = new Map()
  const listeners = new Set<() => void>()
  const sending = new Set<string>()
  const change = (path: string, viewed?: boolean) => {
    const next = new Map(pressed)
    if (viewed === undefined) next.delete(path)
    else next.set(path, viewed)
    pressed = next
    for (const listener of listeners) listener()
  }
  return {
    read: () => pressed,
    subscribe: (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    press: async (path, viewed, send) => {
      change(path, viewed)
      if (sending.has(path)) return
      sending.add(path)
      for (;;) {
        const wanted = pressed.get(path) === true
        // A later press goes on by itself, whatever became of this one.
        const isLast = () => pressed.get(path) === wanted
        try {
          await send(wanted)
          if (!isLast()) continue
          done(path, wanted)
        } catch (error) {
          if (!isLast()) continue
          failed(path, error)
        }
        break
      }
      sending.delete(path)
      change(path)
    },
  }
}
