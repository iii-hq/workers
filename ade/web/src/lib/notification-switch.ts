/**
 * Whether the person is told of a chat (`notifications::settings::*`): on, off,
 * or only of what they named. The worker keeps it, for a chat, a project and
 * everything; this reads one chat's and writes it.
 */

import { useCallback, useEffect, useRef, useState } from 'react'
import { getIiiClient } from '@/lib/iii-client'

const GET = 'notifications::settings::get'
const SET = 'notifications::settings::set'
const ON_CHANGED = 'notifications::on-settings-changed'
const WATCH_FN = 'ade::notification-switch-watch'

const MODES = ['inherit', 'on', 'off'] as const
export type SwitchMode = (typeof MODES)[number]

export interface Except {
  topic: string
  /** What it is, in a sentence. */
  says?: string
  /** An agent wrote that sentence. */
  by_agent?: boolean
}

/** What a chat, a project or everything says. */
export interface Switch {
  mode: SwitchMode
  except: Except[]
}

/** With who set it: an agent, or the app or a program. */
export interface KeptSwitch extends Switch {
  byAgent: boolean
  atMs: number
  /** What stood there before an agent set this. */
  before?: Switch
}

export interface ChatSwitch {
  /** The chat it belongs to: of a side chat, its main chat. */
  id?: string
  chat?: KeptSwitch
  /** What holds for it now, whoever says so. */
  on: boolean
  /** Its project says something of its own. */
  project: boolean
}

export interface SwitchChange {
  sessionId?: string
  projectId?: string
  before?: KeptSwitch
  now: Switch
  byAgent: boolean
}

type Raw = Record<string, unknown>
const record = (value: unknown): Raw =>
  value && typeof value === 'object' ? (value as Raw) : {}

function parseSwitch(value: unknown): Switch | undefined {
  const { mode, except } = record(value)
  const known = MODES.find((name) => name === mode)
  if (!known) return undefined
  const excepts = (Array.isArray(except) ? except : []).flatMap((one) => {
    const { topic, says, by_agent } = record(one)
    if (typeof topic !== 'string') return []
    return [
      {
        topic,
        ...(typeof says === 'string' ? { says } : {}),
        by_agent: by_agent === true,
      },
    ]
  })
  return { mode: known, except: excepts }
}

function parseKept(value: unknown): KeptSwitch | undefined {
  const parsed = parseSwitch(value)
  const { agent, at_ms } = record(record(value).set_by)
  const before = parseSwitch(record(value).before)
  return (
    parsed && {
      ...parsed,
      byAgent: agent === true,
      atMs: typeof at_ms === 'number' ? at_ms : 0,
      ...(before ? { before } : {}),
    }
  )
}

const saysNothing = ({ mode, except }: Switch) =>
  mode === 'inherit' && except.length === 0

export function parseChatSwitch(value: unknown): ChatSwitch {
  const { session_id, chat, project, holds } = record(value)
  const kept = parseKept(chat)
  const own = parseSwitch(project)
  return {
    ...(typeof session_id === 'string' ? { id: session_id } : {}),
    ...(kept ? { chat: kept } : {}),
    on: record(holds).on !== false,
    project: own !== undefined && !saysNothing(own),
  }
}

export function parseSwitchChange(value: unknown): SwitchChange | null {
  const { session_id, project_id, before, now, set_by } = record(value)
  const parsed = parseSwitch(now)
  if (!parsed) return null
  const kept = parseKept(before)
  return {
    ...(typeof session_id === 'string' ? { sessionId: session_id } : {}),
    ...(typeof project_id === 'string' ? { projectId: project_id } : {}),
    ...(kept ? { before: kept } : {}),
    now: parsed,
    byAgent: record(set_by).agent === true,
  }
}

const TOPICS: Record<string, string> = {
  'needs-you': 'Questions and approvals',
  failed: 'Failures',
  limit: 'Usage limit',
  done: 'Finished turns',
}

/** A topic in words: `build-red` is "Build red". */
export function topicName(topic: string): string {
  if (Object.hasOwn(TOPICS, topic)) return TOPICS[topic]
  const words = topic.replaceAll('-', ' ').trim()
  const name = words.charAt(0).toUpperCase() + words.slice(1)
  // An agent named it, so it never reads like one of iii's.
  return Object.values(TOPICS).includes(name) ? `“${topic}”` : name
}

/** The switches this page has set: it needs no word that somebody did. */
const own = new Set<string>()
const nameOf = (where: object, { mode, except }: Switch) =>
  JSON.stringify([where, mode, except.map(({ topic }) => topic)])

export type Where =
  | { session_id: string }
  | { project_id: string }
  | { all: true }

export async function setSwitch(
  where: Where,
  { mode, except }: Switch,
  /** An agent may decide there again, after the person took back what it set. */
  agentMay = false,
): Promise<ChatSwitch> {
  const client = await getIiiClient()
  const name = nameOf(where, { mode, except })
  own.add(name)
  setTimeout(() => own.delete(name), 10_000)
  const answer = await client.call(SET, {
    ...where,
    mode,
    except: except.map(({ topic, says }) => ({
      topic,
      ...(says ? { says } : {}),
    })),
    ...(agentMay ? { agent_may: true } : {}),
  })
  return parseChatSwitch(answer)
}

/** Whether this page made the change, so that its answer is in sight already. */
export function isOwnChange(change: SwitchChange): boolean {
  const { sessionId, projectId, now } = change
  const where: Where = sessionId
    ? { session_id: sessionId }
    : projectId
      ? { project_id: projectId }
      : { all: true }
  return own.has(nameOf(where, now))
}

/** Every change, whoever made it. */
export function onSwitched(
  listener: (change: SwitchChange) => void,
): () => void {
  let over = false
  let stop = () => {}
  void getIiiClient()
    .then((client) => {
      if (over) return
      const fn = `${WATCH_FN}::${Math.random().toString(36).slice(2, 10)}`
      const off = client.on(fn, (payload: unknown) => {
        const change = parseSwitchChange(payload)
        if (change) listener(change)
      })
      const end = client.observe(ON_CHANGED, `${fn}::${client.browserId}`)
      stop = () => {
        end()
        off()
      }
    })
    .catch(() => {})
  return () => {
    over = true
    stop()
  }
}

export interface UsedSwitch {
  value: ChatSwitch | null
  /** It could not be read or written, in words. */
  error: string | null
  set: (next: Switch, agentMay?: boolean) => Promise<void>
}

/** A read that failed is tried again after this. */
const AGAIN_MS = 5_000

/** One chat's, while something shows it (`active`). */
export function useChatSwitch(sessionId: string, active: boolean): UsedSwitch {
  const [value, setValue] = useState<ChatSwitch | null>(null)
  const [error, setError] = useState<string | null>(null)
  /** Counts reads and writes: an answer from before the last one is old. */
  const asked = useRef(0)

  useEffect(() => {
    if (!active) return
    let over = false
    let again: ReturnType<typeof setTimeout> | undefined
    /** Known once it was read. */
    let id = sessionId
    const read = async () => {
      clearTimeout(again)
      asked.current += 1
      const mine = asked.current
      const isOld = () => over || mine !== asked.current
      try {
        const client = await getIiiClient()
        const answer = await client.call(GET, { session_id: sessionId })
        if (isOld()) return
        const next = parseChatSwitch(answer)
        id = next.id ?? sessionId
        setValue(next)
        setError(null)
      } catch {
        if (isOld()) return
        setError('This could not be read. It is tried again.')
        again = setTimeout(() => void read(), AGAIN_MS)
      }
    }
    void read()
    // A project's and everything's count for it too.
    const offSwitched = onSwitched((change) => {
      if (!change.sessionId || change.sessionId === id) void read()
    })
    // What was switched while the connection was gone.
    let connected = true
    let offConnection = () => {}
    void getIiiClient()
      .then((client) => {
        if (over) return
        offConnection = client.addConnectionStateListener((state) => {
          const back = state === 'connected' && !connected
          connected = state === 'connected'
          if (back) void read()
        })
      })
      .catch(() => {})
    return () => {
      over = true
      clearTimeout(again)
      offSwitched()
      offConnection()
    }
  }, [sessionId, active])

  const set = useCallback(
    async (next: Switch, agentMay = false) => {
      asked.current += 1
      const mine = asked.current
      try {
        const answer = await setSwitch(
          { session_id: sessionId },
          next,
          agentMay,
        )
        if (mine !== asked.current) return
        setValue(answer)
        setError(null)
      } catch {
        setError('This was not saved. Try again in a moment.')
      }
    },
    [sessionId],
  )
  return { value, error, set }
}
