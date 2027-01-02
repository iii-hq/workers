import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { z } from 'zod'
import { runStatusSchema, safeParseResponse } from '../lib/parsers'
import { observeChanges } from './observe'

const summary = z.object({
  run_id: z.string(),
  title: z.string().nullish(),
  caller_session_id: z.string().nullish(),
  created_at: z.number(),
  status: runStatusSchema,
  waiting_approval: z.boolean(),
  paused: z.boolean(),
  done: z.number(),
  steps: z.number(),
  result_error: z.string().nullish(),
  // An older worker doesn't say it.
  kept_until: z.number().nullish(),
})
const pageSchema = z.object({
  runs: z.array(summary),
  total: z.number(),
  approvals_unknown: z.boolean().optional(),
})
export type Summary = z.infer<typeof summary>
type Page = z.infer<typeof pageSchema> & { details: Map<string, number> }
type Failure = 'missing' | 'error'

function subscribe(change: () => void) {
  document.addEventListener('visibilitychange', change)
  return () => document.removeEventListener('visibilitychange', change)
}

const inSight = () => !document.hidden
export function usePageVisible(visible = true) {
  return useSyncExternalStore(subscribe, inSight, () => false) && visible
}

const FALLBACK_MS = 60_000

export function usePage(iii: ExtensionIii, active: boolean, offset: number) {
  const [page, setPage] = useState<Page>()
  const [failure, setFailure] = useState<Failure>()
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    if (!active) return
    let disposed = false
    let reading = false
    let timer: number | undefined
    let all = false
    let changed = new Set<string>()
    let recovering = false

    // A change during a read may be newer than the reply. Coalesce a burst
    // into one more read, and start the next timer only after the reply.
    const refresh = async (runId?: string): Promise<void> => {
      if (disposed || document.hidden) return
      if (runId) changed.add(runId)
      else all = true
      if (!reading) await read()
    }
    const read = async () => {
      if (disposed || document.hidden) return
      window.clearTimeout(timer)
      reading = true
      const updateAll = all || recovering
      const updates = changed
      all = false
      changed = new Set()
      try {
        const reply = await iii.call('workflow::list-all', { offset }, { timeoutMs: 15_000 })
        if (disposed) return
        const next = safeParseResponse(pageSchema, reply)
        if (!next) throw new Error('Invalid workflow list')
        // Leave other unfolded runs alone when a single run changed.
        setPage((prior) => {
          const details = new Map<string, number>()
          for (const run of next.runs) {
            const previous = prior?.details.get(run.run_id) ?? 0
            details.set(run.run_id, previous + (updateAll || updates.has(run.run_id) ? 1 : 0))
          }
          return { ...next, details }
        })
        setFailure(undefined)
        recovering = !!next.approvals_unknown
      } catch (error) {
        if (disposed) return
        const missing =
          errorCode(error)?.toLowerCase() === 'function_not_found' ||
          /function_not_found|function .*not (found|registered)|unknown function/i.test(errorMessage(error))
        recovering = true
        setFailure(missing ? 'missing' : 'error')
        if (missing) return
      } finally {
        reading = false
      }
      if (all || changed.size) {
        void read()
      } else if (recovering || !watch.live()) {
        timer = window.setTimeout(refresh, FALLBACK_MS)
      }
    }

    const watch = observeChanges(iii, refresh)
    const focus = () => {
      void refresh()
    }
    let mounted = false
    const offConnection = iii.addConnectionStateListener?.((state) => {
      // The SDK immediately reports the current state on registration.
      if (mounted && state === 'connected') void watch.reconnect()
    })
    mounted = true
    window.addEventListener('focus', focus)
    void refresh()
    return () => {
      disposed = true
      window.clearTimeout(timer)
      window.removeEventListener('focus', focus)
      offConnection?.()
      watch.stop()
    }
  }, [iii, active, offset, attempt])

  return {
    page,
    failure,
    retry: () => {
      setFailure(undefined)
      setAttempt((n) => n + 1)
    },
  }
}

const chat = z.object({ meta: z.object({ title: z.string().nullish() }) })

/** Fetch each chat's name once, independently of list refreshes. */
export function useChatNames(iii: ExtensionIii, active: boolean, page?: Page) {
  const seen = useRef(new Set<string>())
  const [names, setNames] = useState(new Map<string, string>())
  useEffect(() => {
    if (!active || document.hidden) return
    for (const run of page?.runs ?? []) {
      const id = run.caller_session_id
      if (!id || seen.current.has(id)) continue
      seen.current.add(id)
      void iii.call('session::get', { session_id: id }).then(
        (reply) => {
          const title = safeParseResponse(chat, reply)?.meta.title?.trim()
          if (title) setNames((prior) => new Map(prior).set(id, title))
        },
        () => {}, // The session id is still a working link.
      )
    }
  }, [active, iii, page])
  return names
}
