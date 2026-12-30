import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { subscribeChanges } from '../page-state'
import { type AgentSession, type SessionRow, type TreeLink, toAgentSession } from './agent-tree'

/** One `session::list` page; the store clamps larger asks to its own maximum. */
const PAGE = 200
/** Pages read at most: the newest 1,000 sessions cover every live run, and the tree never pages on its own. */
const MAX_PAGES = 5
/** A message landed in a session: a prompt reaching an agent, or its reply. */
const MESSAGE_EVENT = 'session::on-message-added'
/** session-manager's events after which the tree reads again: a session started, got a message, changed state, was
 * renamed or went away. That it happened is enough, so nothing of the event is asked for: a message of any chat may
 * be a tool's whole output. */
const CHANGES = [
  'session::on-created',
  MESSAGE_EVENT,
  'session::on-status-changed',
  'session::on-meta-updated',
  'session::on-deleted',
].map((function_id) => ({ function_id, capture: [] }))
/** What a person or a parent agent says to a session. */
const PROMPTS = { function_id: MESSAGE_EVENT, filters: { 'input.message.role': { $eq: 'user' } } }
/** Reads at most this often while events keep coming (a burst is one read, a stream is one a second). */
const MIN_READ_GAP_MS = 1000

/** Each mounted tree registers its own handlers: two panes must not share one. */
let instances = 0

type ListResponse = { sessions?: SessionRow[]; next_cursor?: string | null }
type LinksResponse = { links?: TreeLink[] }
type MessageAdded = { session_id?: string }

/** Every session a person or an automation runs (e2e suites stay out), newest first. */
async function readSessions(iii: ExtensionIii, active: () => boolean): Promise<AgentSession[]> {
  const rows: SessionRow[] = []
  let cursor: string | null | undefined
  for (let page = 0; page < MAX_PAGES; page += 1) {
    const reply = await iii.call<ListResponse>(
      'session::list',
      { limit: PAGE, order: 'updated_desc', kinds: ['user', 'automation'], ...(cursor ? { cursor } : {}) },
      { timeoutMs: 10_000 },
    )
    rows.push(...(reply?.sessions ?? []))
    cursor = reply?.next_cursor
    if (!cursor || !active()) break
  }
  return rows.map(toAgentSession)
}

/**
 * The ticket ↔ session links kanban recorded from each change's own session. `null` when this kanban predates
 * them (the tree then places sessions by their names, as before); `undefined` when the read failed this time (the
 * links read before still stand: a timeout must not hand placement back to name guesses).
 */
async function readLinks(iii: ExtensionIii, projectId: string | null): Promise<TreeLink[] | null | undefined> {
  try {
    const reply = await iii.call<LinksResponse>('kanban::sessions::links', projectId ? { project_id: projectId } : {}, {
      timeoutMs: 10_000,
    })
    return reply?.links ?? []
  } catch (caught) {
    return /function_not_found|not found|unknown function/i.test(errorMessage(caught)) ? null : undefined
  }
}

export type AgentSessions = {
  sessions: AgentSession[]
  /** Exact links, or `null` on a kanban without them. */
  links: TreeLink[] | null
  /** When a prompt (a user-role message: a person's, or a parent agent's task) last reached each session. */
  prompted: ReadonlyMap<string, number>
  /** True until the first read settles. */
  loading: boolean
  /** Why the sessions could not be read (session-manager missing or down); the tickets still show. */
  error: string | null
  reload: () => void
}

/**
 * The agent sessions and their ticket links, kept live while the tree is on screen. session-manager's and
 * kanban's events schedule a quiet re-read — at most one a second while they keep coming, so a run streaming
 * events is read steadily instead of never — and so does coming back to the tab.
 */
export function useAgentSessions(iii: ExtensionIii, enabled: boolean, projectId: string | null): AgentSessions {
  const [sessions, setSessions] = useState<AgentSession[]>([])
  const [links, setLinks] = useState<TreeLink[] | null>(null)
  const [prompted, setPrompted] = useState<ReadonlyMap<string, number>>(new Map())
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const seq = useRef(0)
  const timer = useRef<number | undefined>(undefined)
  const lastRead = useRef(0)

  /** One read at a time: events during a read ask for one more after it, so a slow store still updates. */
  const reading = useRef(false)
  const again = useRef(false)
  const read = useCallback(async () => {
    if (reading.current) {
      again.current = true
      return
    }
    reading.current = true
    // `seq` moves only on teardown or a new project: a read started before either is dropped.
    const token = seq.current
    lastRead.current = Date.now()
    try {
      const [next, nextLinks] = await Promise.all([readSessions(iii, () => token === seq.current), readLinks(iii, projectId)])
      if (token !== seq.current) return
      setSessions(next)
      if (nextLinks !== undefined) setLinks(nextLinks)
      setError(null)
    } catch (caught) {
      if (token !== seq.current) return
      setError(errorMessage(caught))
    } finally {
      reading.current = false
      if (token === seq.current) setLoading(false)
      // Asked for during this read (by events, or by a new project's first read): it runs now, with the latest
      // `read` — a teardown in between left no subscription to ask, so nothing is queued then.
      if (again.current) {
        again.current = false
        void readRef.current()
      }
    }
  }, [iii, projectId])
  const readRef = useRef(read)
  readRef.current = read

  /** Throttled: the first event reads soon, a stream reads once a second, the last one is never lost. */
  const schedule = useCallback(() => {
    if (timer.current !== undefined) return
    const wait = Math.max(150, MIN_READ_GAP_MS - (Date.now() - lastRead.current))
    timer.current = window.setTimeout(() => {
      timer.current = undefined
      void read()
    }, wait)
  }, [read])

  useEffect(() => {
    if (!enabled) return
    void read()
    const n = ++instances
    const changeHandler = `iii::kanban-ui::sessions-${n}`
    const promptHandler = `iii::kanban-ui::prompts-${n}`
    const offChange = iii.on(changeHandler, () => schedule())
    const offPrompt = iii.on<MessageAdded>(promptHandler, (event) => {
      const id = event?.session_id
      if (id) setPrompted((current) => new Map(current).set(id, Date.now()))
    })
    const offObservers = [
      ...CHANGES.map((source) => iii.observe(source, `${changeHandler}::${iii.browserId}`)),
      iii.observe(PROMPTS, `${promptHandler}::${iii.browserId}`),
    ]
    // A ticket write may carry a new link (its activity names the session that made it).
    const offKanban = subscribeChanges(iii, () => schedule())
    const onVisible = () => {
      if (document.visibilityState === 'visible') schedule()
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      document.removeEventListener('visibilitychange', onVisible)
      for (const off of offObservers) off()
      offChange()
      offPrompt()
      offKanban()
      window.clearTimeout(timer.current)
      timer.current = undefined
      seq.current += 1
      again.current = false
    }
  }, [enabled, iii, read, schedule])

  return { sessions, links, prompted, loading, error, reload: read }
}
