import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { z } from 'zod'
import { WORKFLOW_IDLE_LIST_MS, WORKFLOW_REFRESH_MS } from '../context-section/use-runs'
import { runStatusSchema, safeParseResponse } from '../lib/parsers'
import { isLiveRun } from '../lib/run-view'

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
})
const pageSchema = z.object({
  runs: z.array(summary),
  total: z.number(),
  approvals_unknown: z.boolean().optional(),
})
export type Summary = z.infer<typeof summary>
type Page = z.infer<typeof pageSchema>
type Failure = 'missing' | 'error'

function subscribe(change: () => void) {
  document.addEventListener('visibilitychange', change)
  return () => document.removeEventListener('visibilitychange', change)
}

const inSight = () => !document.hidden
export function usePageVisible(visible = true) {
  return useSyncExternalStore(subscribe, inSight, () => false) && visible
}

let instance = 0

export function usePage(iii: ExtensionIii, active: boolean, offset: number) {
  const [page, setPage] = useState<Page>()
  const [failure, setFailure] = useState<Failure>()
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    if (!active) return
    let disposed = false
    let reading = false
    let again = false
    let timer: number | undefined

    // A completion during a read may be newer than the reply. Coalesce a burst
    // into one more read, and start the next timer only after the reply.
    const refresh = async () => {
      if (disposed || document.hidden) return
      window.clearTimeout(timer)
      if (reading) {
        again = true
        return
      }
      reading = true
      let delay = WORKFLOW_IDLE_LIST_MS
      try {
        const reply = await iii.call('workflow::list-all', { offset }, { timeoutMs: 15_000 })
        if (disposed) return
        const next = safeParseResponse(pageSchema, reply)
        if (!next) throw new Error('Invalid workflow list')
        setPage(next)
        setFailure(undefined)
        if (next.runs.some((run) => isLiveRun(run.status))) delay = WORKFLOW_REFRESH_MS
      } catch (error) {
        if (disposed) return
        const missing =
          errorCode(error)?.toLowerCase() === 'function_not_found' ||
          /function_not_found|function .*not (found|registered)|unknown function/i.test(errorMessage(error))
        setFailure(missing ? 'missing' : 'error')
        if (missing) return
      } finally {
        reading = false
      }
      if (again) {
        again = false
        void refresh()
      } else {
        timer = window.setTimeout(refresh, delay)
      }
    }

    const id = `iii::workflow_page_${++instance}`
    let offHandler: (() => void) | undefined
    let offObserver: (() => void) | undefined
    try {
      offHandler = iii.on(id, refresh)
      offObserver = iii.observe('workflow::on-run-completed', `${id}::${iii.browserId}`)
    } catch {
      // Older consoles can still catch up on focus and on the next timer.
    }
    window.addEventListener('focus', refresh)
    void refresh()
    return () => {
      disposed = true
      window.clearTimeout(timer)
      window.removeEventListener('focus', refresh)
      try {
        offObserver?.()
      } finally {
        offHandler?.()
      }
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
