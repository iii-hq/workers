import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { z } from 'zod'
import { runStatusSchema, safeParseResponse } from '../lib/parsers'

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

const FALLBACK_MS = 60_000
// Match the worker's node sessions and the direct children indexed by holds.
const node = { 'input.session_id': { $prefix: 'wf_' } }
const approval = { $or: [node, { 'input.session_metadata.parent_session_id': { $prefix: 'wf_' } }] }
const changes = [
  { function_id: 'workflow::on-run-completed' },
  { function_id: 'workflow::start' },
  { function_id: 'workflow::pause' },
  { function_id: 'workflow::resume' },
  { function_id: 'workflow::skip' },
  { function_id: 'workflow::tick', filters: { 'output.skipped': { $eq: false } } },
  { function_id: 'harness::on-turn-started', filters: node },
  { function_id: 'harness::on-turn-completed', filters: node },
  { function_id: 'approval::on-pending-created', filters: approval },
  { function_id: 'approval::on-pending-resolved', filters: approval },
]

let instance = 0

function observeChanges(iii: ExtensionIii, refresh: () => Promise<void>) {
  const id = `iii::workflow_page_${++instance}`
  const dispose: Array<() => void> = []
  try {
    dispose.push(iii.on(id, refresh))
  } catch {
    return
  }
  for (const change of changes) {
    try {
      // A successful call is enough. Leave turn results and approval details out.
      const source = { ...change, capture: [] }
      dispose.push(iii.observe(source, `${id}::${iii.browserId}`))
    } catch {
      // One unavailable source shouldn't stop the others.
    }
  }
  return () => {
    for (const off of dispose.reverse()) {
      try {
        off()
      } catch {
        // Keep releasing the other observers and the handler.
      }
    }
  }
}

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

    // A change during a read may be newer than the reply. Coalesce a burst
    // into one more read, and start the next timer only after the reply.
    const refresh = async () => {
      if (disposed || document.hidden) return
      window.clearTimeout(timer)
      if (reading) {
        again = true
        return
      }
      reading = true
      try {
        const reply = await iii.call('workflow::list-all', { offset }, { timeoutMs: 15_000 })
        if (disposed) return
        const next = safeParseResponse(pageSchema, reply)
        if (!next) throw new Error('Invalid workflow list')
        setPage(next)
        setFailure(undefined)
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
        timer = window.setTimeout(refresh, FALLBACK_MS)
      }
    }

    const stopObserving = observeChanges(iii, refresh)
    window.addEventListener('focus', refresh)
    void refresh()
    return () => {
      disposed = true
      window.clearTimeout(timer)
      window.removeEventListener('focus', refresh)
      stopObserving?.()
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
