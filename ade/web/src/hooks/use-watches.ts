/**
 * The state of each watch this chat's observers belong to. It is read when
 * the panel comes into sight and again whenever `reread` changes, never on an
 * interval. What moves `reread` is the window's focus, a turn, and the chat's
 * own record of the watch's event. The console does not observe that event:
 * to some workers that counts as somebody listening, and would keep a watch
 * going that the chat has given up.
 */
import { errorCode } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  disposeSessionObserver,
  type SessionObserverInfo,
} from '@/lib/backend/observers'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import {
  parseWatch,
  type WatchState,
  type WatchTarget,
  watchTarget,
} from '@/lib/watches'

export interface ChatWatch extends WatchTarget {
  state: WatchState
  /** This chat's observers of it, those that have ended too. */
  observers: readonly SessionObserverInfo[]
}

/** Well under the client's five minutes: a dialog waits for `unwatch`. */
const TIMEOUT_MS = { 'watch-status': 15_000, unwatch: 30_000 }
/** A worker that restarts is back by then. */
const READ_AGAIN_MS = 20_000

async function callWatch(target: WatchTarget, verb: keyof typeof TIMEOUT_MS) {
  const client = await getIiiClient()
  return parseWatch(
    await client.call(
      `${target.prefix}::${verb}`,
      { watch_id: target.watchId },
      {
        timeoutMs: TIMEOUT_MS[verb],
        ...(target.namespace ? { namespace: target.namespace } : {}),
      },
    ),
  )
}

/**
 * The worker answers, and has no such watch (any more): `watch_not_found`, by
 * docs/sops/events-and-watches.md. The `github` worker had no code for it at
 * first, only these words. Anything else that is not found says nothing about
 * the watch.
 */
const isUnknownWatch = (error: unknown) =>
  errorCode(error)?.toLowerCase() === 'watch_not_found' ||
  /(^|: )watch not found\.?$/i.test(errText(error))

/**
 * End a watch, or throw why it did not. Only the worker's own word counts as an
 * end: a state that is not live, or that it does not know the watch (null then).
 * After any other answer it is asked once more, since a watch can have ended
 * with only the answer lost.
 */
async function stopWatch(watch: WatchTarget): Promise<WatchState | null> {
  let reason = ''
  const failed = (error: unknown) => {
    reason ||= `: ${errText(error)}`
    return null
  }
  let state = await callWatch(watch, 'unwatch').catch(failed)
  let gone = false
  if (!state || state.live)
    state = await callWatch(watch, 'watch-status').catch((error) => {
      gone = isUnknownWatch(error)
      return failed(error)
    })
  if (gone || (state && !state.live)) return state
  throw new Error(
    `${state ? 'Still watching, and this chat is still told' : WATCH_UNSURE}${reason}`,
  )
}

/** How the error starts when nobody knows whether the watch ended. */
export const WATCH_UNSURE = 'Could not confirm that it stopped'
/** How the error starts when only the observer could not be removed. */
export const WATCH_IS_OFF = 'The watch is off'

export function useWatches(
  /** The section's rows, active observers first. */
  rows: readonly SessionObserverInfo[],
  {
    sessionId,
    live,
    active,
    reread,
  }: {
    sessionId: string
    /** The ids of the observers that are still there. */
    live: ReadonlySet<string>
    active: boolean
    reread: string
  },
) {
  const [states, setStates] = useState<ReadonlyMap<string, WatchState>>(
    new Map(),
  )
  /** How often each was stopped here. A read from before a stop, answered after
   * it, says nothing any more. */
  const stops = useRef(new Map<string, number>())
  const groups = useMemo(() => {
    const byKey = new Map<
      string,
      { target: WatchTarget; observers: SessionObserverInfo[] }
    >()
    for (const observer of rows) {
      const target = watchTarget(observer)
      if (!target) continue
      const group = byKey.get(target.key)
      if (!group) byKey.set(target.key, { target, observers: [observer] })
      else {
        group.observers.push(observer)
        if (!group.target.namespace) group.target = target
      }
    }
    return byKey
  }, [rows])

  // With the namespace: once that is known, the worker is asked there. With the
  // observers: a new one of a watch that had ended may be there because it goes
  // on again, under the same id.
  const keys = [...groups.values()]
    .map(({ target, observers }) =>
      [
        target.namespace ?? '',
        target.key,
        ...observers.map(({ id }) => id).sort(),
      ].join('\0'),
    )
    .sort()
    .join('\n')
  // biome-ignore lint/correctness/useExhaustiveDependencies: keys stands for groups, reread is a re-read token
  useEffect(() => {
    if (!active || groups.size === 0) return
    let current = true
    const timers = new Set<ReturnType<typeof setTimeout>>()
    const keep = (
      { key }: WatchTarget,
      from: (known: WatchState | undefined) => WatchState | null | undefined,
    ) => {
      if (!current) return
      setStates((all) => {
        const next = new Map(all)
        const state = from(all.get(key))
        if (state) next.set(key, state)
        else next.delete(key)
        return next
      })
    }
    // A worker without `watch-status`, or one that never answered, leaves the
    // observer's own row in place. One that answered before keeps its row.
    // Either can be a worker that restarts, so it is asked once more after that.
    const read = (target: WatchTarget, again: boolean) => {
      const stopped = stops.current.get(target.key)
      const isLate = () => stops.current.get(target.key) !== stopped
      callWatch(target, 'watch-status').then(
        (state) => {
          if (!isLate()) keep(target, () => state)
        },
        (error) => {
          if (isLate()) return
          if (isUnknownWatch(error)) return keep(target, () => null)
          keep(target, (known) => known && { ...known, silent: true })
          if (again && current)
            timers.add(setTimeout(() => read(target, false), READ_AGAIN_MS))
        },
      )
    }
    for (const { target } of groups.values()) read(target, true)
    return () => {
      current = false
      for (const timer of timers) clearTimeout(timer)
    }
  }, [active, keys, reread])

  /**
   * The rows with one per watch, and the watch that stands in each. What is
   * still going comes first, also a watch whose observer is gone for the
   * moment: only the first few rows show. One that was just turned off keeps
   * its place until its observer is gone too, and its dialog with it.
   */
  const listing = useMemo(() => {
    const byRow = new Map<string, ChatWatch>()
    const covered = new Set<string>()
    for (const [key, { target, observers }] of groups) {
      const state = states.get(key)
      if (!state) continue
      // Details open on the observer that is there, else on the last one.
      const row = live.has(observers[0].id)
        ? observers[0]
        : observers[observers.length - 1]
      byRow.set(row.id, { ...target, state, observers })
      for (const observer of observers)
        if (observer !== row) covered.add(observer.id)
    }
    const shown = rows.filter((row) => !covered.has(row.id))
    const goesOn = (row: SessionObserverInfo) =>
      byRow.get(row.id)?.state.live || live.has(row.id)
    return {
      rows: [...shown.filter(goesOn), ...shown.filter((row) => !goesOn(row))],
      byRow,
    }
  }, [groups, live, rows, states])

  /**
   * End the watch, then remove its observers. In this order a failure loses
   * nothing: a watch that cannot be stopped keeps its observer, and an
   * observer that cannot be removed has nothing left to deliver.
   */
  const turnOff = useCallback(
    async (watch: ChatWatch) => {
      if (watch.state.live) {
        const ended: WatchState = (await stopWatch(watch)) ?? {
          ...watch.state,
          live: false,
          status: 'stopped',
          stoppedBecause: 'unwatched',
        }
        stops.current.set(watch.key, (stops.current.get(watch.key) ?? 0) + 1)
        setStates((all) => new Map(all).set(watch.key, ended))
      }
      try {
        const client = await getIiiClient()
        for (const { id } of watch.observers)
          if (live.has(id)) await disposeSessionObserver(client, id, sessionId)
      } catch (error) {
        throw new Error(
          `${WATCH_IS_OFF}, but its observer is still listed: ${errText(error)}`,
        )
      }
    },
    [live, sessionId],
  )

  return { ...listing, turnOff }
}
