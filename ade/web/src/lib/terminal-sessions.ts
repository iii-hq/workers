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
import { errText, isFunctionNotFound } from '@/lib/errors'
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

const RETRY_MS = 2_000

/**
 * A read that failed is tried again, a few times: the worker says a change
 * once. An older worker has no such list, and nothing to try again for.
 */
function read(retries = 3) {
  const seq = latest + 1
  call(TERMINALS_LIST_FN, {}).catch((error: unknown) => {
    if (retries === 0 || isFunctionNotFound(error)) return
    setTimeout(() => {
      if (watchers > 0 && seq === latest) read(retries - 1)
    }, RETRY_MS)
  })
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
    subscribeObserved(TERMINALS_CHANGED_FN, {}, () => read(), {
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

/**
 * Shows the person's answer at once, and has the worker keep it. One that
 * failed is taken back, unless something newer came, and thrown.
 */
async function answer(
  payload: Record<string, unknown>,
  shown: Partial<TerminalSessions>,
): Promise<void> {
  const { ask, sessions } = state
  patch({ ...shown, failed: null })
  const seq = latest + 1
  try {
    await call(TERMINALS_SET_FN, payload)
  } catch (error) {
    if (seq === latest) patch({ ask, sessions })
    // The worker may have it all the same: a call that timed out does.
    read()
    throw error
  }
}

/** "Not now": these sessions are not asked about again. One that was not kept shows again. */
export function dismissTerminalSessions(ids: string[]): Promise<void> {
  return answer(
    { dismiss: ids },
    { sessions: state.sessions.filter((s) => !ids.includes(s.id)) },
  ).catch(() => undefined)
}

/** Whether to ask about new sessions at all. */
export function askAboutTerminalSessions(ask: boolean): Promise<void> {
  return answer({ ask }, { ask, sessions: [] })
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
    // A list asked for before the chat had the session still names it.
    latest += 1
    patch({
      continuing: null,
      sessions: state.sessions.filter((s) => s.id !== session.id),
    })
    read()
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
