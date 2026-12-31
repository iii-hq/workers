/**
 * The Claude Code sessions a person started in a terminal and no chat
 * continues. provider-claude-code finds them and keeps the answers, so every
 * open ADE asks about the same ones, once.
 *
 * The list is read when something first shows it, on each
 * `claude-code::terminals::on-changed`, and when the page is looked at again:
 * a page that slept missed the events. An older provider-claude-code has no
 * such list, and nothing shows.
 */

import { useEffect, useMemo, useSyncExternalStore } from 'react'
import { getDefaultBackend } from '@/lib/backend'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import {
  continueHarness,
  conversationTitle,
  importConversation,
} from '@/lib/conversation-import'
import { errText } from '@/lib/errors'
import { useHarnessCatalog } from '@/lib/harnesses'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'

export const TERMINALS_LIST_FN = 'claude-code::terminals::list'
export const TERMINALS_SET_FN = 'claude-code::terminals::set'
export const TERMINALS_CHANGED_FN = 'claude-code::terminals::on-changed'

const CLAUDE_CODE = 'claude-code'

export interface TerminalSession {
  /** Claude Code's own session id. */
  id: string
  title: string
  cwd: string
  startedAtMs: number
}

export interface TerminalSessions {
  /** Whether new sessions are asked about; null while this engine can't say. */
  ask: boolean | null
  /** The ones to ask about, newest first. */
  sessions: TerminalSession[]
  /** The one whose chat is being made. */
  continuing: TerminalSession | null
  /** The one that did not continue, and why. */
  failed: { session: TerminalSession; reason: string } | null
}

export const NO_TERMINAL_SESSIONS: TerminalSessions = {
  ask: null,
  sessions: [],
  continuing: null,
  failed: null,
}

/** A `claude-code::terminals::list` answer; null for anything else. */
export function parseTerminalSessions(
  answer: unknown,
): Pick<TerminalSessions, 'ask' | 'sessions'> | null {
  const { ask, sessions } = (answer ?? {}) as Record<string, unknown>
  if (typeof ask !== 'boolean' || !Array.isArray(sessions)) return null
  return {
    ask,
    sessions: sessions.flatMap((value: unknown) => {
      const row = value as Record<string, unknown> | null
      const id = row?.agent_session_id
      const cwd = row?.cwd
      if (typeof id !== 'string' || typeof cwd !== 'string') return []
      const at = typeof row?.started_at_ms === 'number' ? row.started_at_ms : 0
      const title = typeof row?.title === 'string' ? row.title : ''
      return [
        {
          id,
          cwd,
          startedAtMs: at,
          title: conversationTitle({ title, cwd, created_at: at }),
        },
      ]
    }),
  }
}

let state = NO_TERMINAL_SESSIONS
let seeded = false
const listeners = new Set<() => void>()

function patch(next: Partial<TerminalSessions>) {
  state = { ...state, ...next }
  for (const listener of listeners) listener()
}

/** The latest read or answer; an earlier one that ends after it is dropped. */
let latest = 0

async function call(
  functionId: string,
  payload: Record<string, unknown>,
): Promise<void> {
  const seq = ++latest
  const answer = parseTerminalSessions(
    await (await getIiiClient()).call<unknown>(functionId, payload),
  )
  if (answer && seq === latest) patch(answer)
}

function read() {
  // An older worker, or one that is restarting: its first event reads again.
  void call(TERMINALS_LIST_FN, {}).catch(() => undefined)
}

let watchers = 0
let stopWatching: (() => void) | null = null

/** Follows the list while something shows it. */
function watch(): () => void {
  if (seeded) return () => undefined
  watchers += 1
  if (watchers === 1) {
    let off: (() => void) | null = null
    let live = true
    subscribeObserved(TERMINALS_CHANGED_FN, {}, read, {
      handler: 'iii::console::claude-code-terminals',
    }).then(
      (dispose) => {
        if (live) off = dispose
        else dispose()
      },
      () => undefined,
    )
    const seen = () => {
      if (document.visibilityState === 'visible') read()
    }
    document.addEventListener('visibilitychange', seen)
    read()
    stopWatching = () => {
      live = false
      off?.()
      document.removeEventListener('visibilitychange', seen)
    }
  }
  return () => {
    watchers -= 1
    if (watchers > 0) return
    stopWatching?.()
    stopWatching = null
  }
}

/** "Not now": these sessions are not asked about again. */
export async function dismissTerminalSessions(ids: string[]): Promise<void> {
  const before = state
  patch({
    sessions: state.sessions.filter((s) => !ids.includes(s.id)),
    failed: null,
  })
  try {
    await call(TERMINALS_SET_FN, { dismiss: ids })
  } catch {
    // Not kept: they show again, and the person can answer again.
    patch({ sessions: before.sessions })
  }
}

/** Whether to ask about new sessions at all. A rejection is thrown back with the value restored. */
export async function askAboutTerminalSessions(ask: boolean): Promise<void> {
  const before = state
  patch({ ask, sessions: [], failed: null })
  try {
    await call(TERMINALS_SET_FN, { ask })
  } catch (error) {
    patch({ ask: before.ask, sessions: before.sessions })
    throw error
  }
}

/**
 * Makes the chat that continues `session` and answers its id; null when it
 * could not be made (`failed` says why) or another one is being made.
 */
export async function continueTerminalSession(
  session: TerminalSession,
): Promise<string | null> {
  if (state.continuing) return null
  patch({ continuing: session, failed: null })
  try {
    const made = await importConversation(CLAUDE_CODE, session.id, CLAUDE_CODE)
    patch({
      continuing: null,
      sessions: state.sessions.filter((s) => s.id !== session.id),
    })
    return made.session_id
  } catch (error) {
    patch({ continuing: null, failed: { session, reason: errText(error) } })
    return null
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

const getState = () => state

/** The sessions to ask about, on an engine whose Claude Code can continue them. */
export function useTerminalSessions(): TerminalSessions {
  const real = getDefaultBackend().id === 'real'
  const caps = useChatCapabilities(real)
  const catalog = useHarnessCatalog(real && caps.harnesses)
  const can =
    continueHarness(CLAUDE_CODE, catalog, caps.adoptHarnesses) !== null
  useEffect(() => (can ? watch() : undefined), [can])
  const now = useSyncExternalStore(subscribe, getState, getState)
  return useMemo(() => (can || seeded ? now : NO_TERMINAL_SESSIONS), [can, now])
}

/** Tests and stories: pin the state (no engine reads); null starts over. */
export function seedTerminalSessionsForTests(
  next: Partial<TerminalSessions> | null,
): void {
  seeded = next !== null
  latest += 1
  state = NO_TERMINAL_SESSIONS
  patch(next ?? {})
}
