import type { WorkerId } from './api'

/** Whoever serves the page. It shows every device, whichever worker serves it. */
export type PageWorker = WorkerId | 'devices'

/** The first of these that is there serves the page. */
const ORDER: readonly PageWorker[] = ['ios-simulator', 'android', 'devices']

/** Page scripts load one after the other: one that isn't first waits so long for a better one. */
const SETTLE_MS = 500

interface Desk {
  serving: Map<PageWorker, () => () => void>
  shown: { worker: PageWorker; off: () => void } | null
  settle: () => void
  timer: number
}

/** Shared by the bundles of all workers in this window. */
const DESK = Symbol.for('iii.device-ui.one-page')

function desk(): Desk {
  const shared = globalThis as unknown as { [DESK]?: Desk }
  if (shared[DESK]) return shared[DESK]
  const made: Desk = {
    serving: new Map(),
    shown: null,
    timer: 0,
    settle() {
      const best = ORDER.find((worker) => made.serving.has(worker)) ?? null
      if (made.shown?.worker === best) return
      made.shown?.off()
      const register = best && made.serving.get(best)
      made.shown = best && register ? { worker: best, off: register() } : null
    },
  }
  shared[DESK] = made
  return made
}

/**
 * Offer to serve the page. Of the workers that do, one registers it, and when
 * that one goes the next takes over. Returns what takes the offer back.
 */
export function serveOnePage(worker: PageWorker, register: () => () => void): () => void {
  const { serving } = desk()
  // The same worker's newer script takes the place of its older one.
  if (desk().shown?.worker === worker) {
    desk().shown?.off()
    desk().shown = null
  }
  serving.set(worker, register)
  window.clearTimeout(desk().timer)
  if (worker === ORDER[0]) desk().settle()
  else desk().timer = window.setTimeout(() => desk().settle(), SETTLE_MS)
  return () => {
    if (serving.get(worker) !== register) return
    serving.delete(worker)
    if (desk().shown?.worker === worker) {
      desk().shown?.off()
      desk().shown = null
    }
    window.clearTimeout(desk().timer)
    desk().timer = window.setTimeout(() => desk().settle(), SETTLE_MS)
  }
}
