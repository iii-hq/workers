import type { TraceSource } from '../host'

/** Subscribe to the browser tab being hidden or shown; returns the unsubscribe. */
export type OnVisibilityChange = (listener: () => void) => () => void

export const onVisibilityChange: OnVisibilityChange = (listener) => {
  if (typeof document === 'undefined') return () => {}
  document.addEventListener('visibilitychange', listener)
  return () => document.removeEventListener('visibilitychange', listener)
}

export interface HeldFeed {
  readonly source: TraceSource
  readonly onVisibilityChange: OnVisibilityChange
  /** `true`: the page hears of no change until it is `false` again. */
  hold(held: boolean): void
  /** Whether it is held right now: nobody sees the page. */
  isHeld(): boolean
}

/**
 * The source's live feed, held back while nobody sees the page. The page only
 * reads again when it hears of a change or that the browser tab is back, so a
 * page that hears neither asks for nothing. Once released, it hears that the
 * tab is back if anything changed, or that the feed may have missed changes if
 * it reconnected. Without a feed nobody knows, so then too the tab is back.
 *
 * Reads are never held: one under way when the page is covered settles, and a
 * trace somebody asks for meanwhile opens. A read that waited would outlive
 * its timeout, or its page.
 */
export function createHeldFeed(source: TraceSource): HeldFeed {
  let isHeld = false
  let hasChanged = false
  let hasReconnected = false
  const resyncs = new Set<() => void>()
  const listeners = new Set<() => void>()

  const watch: TraceSource['watch'] = (onTraceIds, onResync, onConnection) => {
    const resync = () => onResync?.()
    resyncs.add(resync)
    const stop = source.watch?.(
      (traceIds) => {
        if (isHeld) hasChanged = true
        else onTraceIds(traceIds)
      },
      () => {
        if (isHeld) hasReconnected = true
        else resync()
      },
      onConnection,
    )
    return () => {
      resyncs.delete(resync)
      stop?.()
    }
  }

  return {
    source: { ...bound(source), ...(source.watch && { watch }) },
    onVisibilityChange: (listener) => {
      listeners.add(listener)
      const stop = onVisibilityChange(() => {
        if (!isHeld) listener()
        else if (document.visibilityState === 'visible') hasChanged = true
      })
      return () => {
        listeners.delete(listener)
        stop()
      }
    },
    isHeld: () => isHeld,
    hold(held) {
      if (isHeld === held) return
      isHeld = held
      if (held) return
      const isStale = hasChanged || !source.watch
      const told = hasReconnected ? resyncs : isStale ? listeners : []
      hasChanged = false
      hasReconnected = false
      for (const tell of [...told]) tell()
    },
  }
}

/** The source's reads, still called on the source: it may be a class. */
function bound(source: TraceSource): TraceSource {
  const { hiddenFunctionIds } = source
  return {
    listTraces: (options) => source.listTraces(options),
    traceSpans: (options) => source.traceSpans(options),
    groupTraces: (params) => source.groupTraces(params),
    logs: (options) => source.logs(options),
    ...(hiddenFunctionIds && {
      hiddenFunctionIds: () => hiddenFunctionIds.call(source),
    }),
  }
}
