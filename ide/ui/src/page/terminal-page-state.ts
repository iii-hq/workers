import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { canComeBack, listTerminals, type TerminalSummary, terminalsOfChat, terminalUi } from './chat-terminals'
import { workspaceValidate } from './coder'
import type { TerminalOutputRouter } from './terminal-output-router'
import { terminalOpenedByHand } from './terminal-view'

/**
 * Whether this window shows the chat's terminals.
 *
 * - `here`: it does.
 * - `elsewhere`: they are on screen somewhere else. `movable` when this browser
 *   holds the key to them, so that they can be shown here instead.
 * - `none`: nothing runs in this chat, and nobody in this window asked for it.
 * - `asking`: the worker has not answered yet.
 */
export interface TerminalPlace {
  place: 'here' | 'elsewhere' | 'none' | 'asking'
  movable: boolean
}

const HERE: TerminalPlace = { place: 'here', movable: false }
const NONE: TerminalPlace = { place: 'none', movable: false }
const LOOK_AGAIN_MS = 5_000

/** What the chat's terminals (`running`) mean for a window that did not open
    them; `held` are the sessions this browser kept a lease for. */
export function terminalPlaceOf(running: readonly TerminalSummary[], held: ReadonlySet<string>): TerminalPlace {
  const shown = running.filter((terminal) => !canComeBack(terminal))
  if (shown.some(({ session_id }) => held.has(session_id))) return { place: 'elsewhere', movable: true }
  if (shown.length < running.length) return HERE
  return shown.length > 0 ? { place: 'elsewhere', movable: false } : NONE
}

/* Which window shows a chat's terminals is written down for the whole browser,
   and a window knows itself over a reload by an id of its own. So a window that
   gave them up asks after a reload like any other. (A duplicated browser tab
   starts with a copy of the id, and counts as the same window.) */
const WINDOW_ID = 'iii::shell-ui::window-id'
const showsKey = (chat: string) => `iii::shell-ui::terminal-window::${chat}`
let unsavedWindowId: string | null = null

function windowId(): string {
  try {
    const known = window.sessionStorage.getItem(WINDOW_ID)
    if (known) return known
    const id = crypto.randomUUID()
    window.sessionStorage.setItem(WINDOW_ID, id)
    return id
  } catch {
    unsavedWindowId ??= crypto.randomUUID()
    return unsavedWindowId
  }
}

function shownByThisWindow(chat: string): boolean {
  try {
    return window.localStorage.getItem(showsKey(chat)) === windowId()
  } catch {
    return false
  }
}

function noteShown(chat: string): () => void {
  try {
    window.localStorage.setItem(showsKey(chat), windowId())
  } catch {
    // Full or blocked: after a reload this window asks like any other.
  }
  return () => {
    if (shownByThisWindow(chat)) window.localStorage.removeItem(showsKey(chat))
  }
}

/** Somebody is in this window and has just pressed something: the page is on
    screen because they chose it (a menu, the palette), not by the shared layout. */
function justChosenHere(): boolean {
  return document.hasFocus() && navigator.userActivation?.isActive === true
}

/**
 * The panel layout is shared, so opening a chat's terminal in one window also
 * mounts the page in every other window with that chat. Only the window that
 * asked for it (`opened`), or that had it before a reload, connects by itself:
 * a second one would take the terminal away or start another shell. The others
 * bring back terminals nobody shows, and otherwise wait to be asked.
 */
export function useTerminalPlace(options: {
  host: Host
  router: TerminalOutputRouter
  chat: string | null
  opened: boolean
  /** Sessions this browser holds a lease for. */
  held: () => ReadonlySet<string>
}): TerminalPlace & { showHere: () => void } {
  const { host, router, chat, opened } = options
  const [chosen] = useState(justChosenHere)
  const [state, setState] = useState<TerminalPlace>(() =>
    chat === null || opened || shownByThisWindow(chat) ? HERE : { place: 'asking', movable: false },
  )
  const { place } = state
  const heldRef = useRef(options.held)
  heldRef.current = options.held
  const look = useCallback(async () => {
    const running = terminalsOfChat(await listTerminals(host), chat ?? '', terminalUi(router.outputFunctionId))
    return terminalPlaceOf(running, heldRef.current())
  }, [chat, host, router])

  useEffect(() => {
    if (opened) setState(HERE)
  }, [opened])

  useEffect(() => {
    // Not undone by a reload, which runs no cleanup: what it is kept for.
    if (chat !== null && place === 'here') return noteShown(chat)
  }, [chat, place])

  useEffect(() => {
    if (place === 'here') return
    let cancelled = false
    const settle = (next: TerminalPlace) => {
      if (cancelled) return
      setState((last) => (last.place === next.place && last.movable === next.movable ? last : next))
    }
    if (place === 'asking') {
      look().then(
        (found) => settle(found.place === 'none' && chosen ? HERE : found),
        () => settle(NONE),
      )
      return () => {
        cancelled = true
      }
    }
    // The other window's shell may only be starting. What is on no screen now is
    // not taken unasked: a window that reloads lets go of it for a moment.
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'hidden') return
      look().then(
        (found) => settle(found.place === 'here' ? { place: 'elsewhere', movable: true } : found),
        () => undefined,
      )
    }, LOOK_AGAIN_MS)
    return () => {
      cancelled = true
      window.clearInterval(timer)
    }
  }, [chosen, look, place])

  const showHere = useCallback(() => {
    const move = () => {
      terminalOpenedByHand()
      setState(HERE)
    }
    if (place !== 'none') return move()
    // Somebody else may have opened one since: ask before taking that.
    look().then((found) => (found.place === 'elsewhere' ? setState(found) : move()), move)
  }, [look, place])

  return { ...state, showHere }
}

/**
 * The chat's folder as the worker names it. `path` stays the last one that could
 * be opened: running terminals don't depend on it, only new ones start there.
 */
export function useTerminalFolder(
  host: Host,
  folder: string | null,
): { path: string | null; error: string | null; retry: () => void } {
  const [path, setPath] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [attempt, setAttempt] = useState(0)
  useEffect(() => {
    void attempt
    if (folder === null) return
    let cancelled = false
    workspaceValidate(host, folder).then(
      (checked) => {
        if (cancelled) return
        setPath(checked.path)
        setError(null)
      },
      (reason: unknown) => {
        if (!cancelled) setError(errorMessage(reason))
      },
    )
    return () => {
      cancelled = true
    }
  }, [host, folder, attempt])
  const retry = useCallback(() => setAttempt((last) => last + 1), [])
  return { path, error, retry }
}
