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
 * - `waiting`: they run, and this window has to be asked before it shows them.
 *   `movable` when it can: nobody has them on screen, or this browser holds the
 *   key to them.
 * - `none`: nothing runs in this chat, and nobody in this window asked for it.
 * - `silent`: the worker didn't answer, so nothing is known.
 * - `asking`: it has not answered yet.
 */
export interface TerminalPlace {
  place: 'here' | 'waiting' | 'none' | 'silent' | 'asking'
  movable: boolean
}

const at = (place: TerminalPlace['place'], movable = false): TerminalPlace => ({ place, movable })
const LOOK_AGAIN_MS = 5_000

/**
 * What runs in a chat (`running`), for a window that does not show it. `held` are
 * the sessions this browser kept a lease for. `free`: taking them, or starting
 * the first, takes nothing off anybody's screen.
 */
export function terminalPlaceOf(
  running: readonly TerminalSummary[],
  held: ReadonlySet<string>,
): TerminalPlace & { free: boolean } {
  if (running.length === 0) return { ...at('none'), free: true }
  const shown = running.filter((terminal) => !canComeBack(terminal))
  const shownByThisBrowser = shown.some(({ session_id }) => held.has(session_id))
  const free = !shownByThisBrowser && shown.length < running.length
  return { ...at('waiting', free || shownByThisBrowser), free }
}

/* Which window shows a chat's terminals is written down for the whole browser,
   and a window knows itself over a reload by an id of its own. (A duplicated
   browser tab starts with a copy of the id, and counts as the same window.) */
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
    // Not run by a reload: exactly what the note is kept for.
    if (shownByThisWindow(chat)) window.localStorage.removeItem(showsKey(chat))
  }
}

/** Events that have opened a page. A page every chat shares is given its last
    one again whenever it comes on screen, and that opens nothing. */
const usedEvents = new Set<number>()

/** Somebody is in this window and has just pressed something: the page is on
    screen because of that (its chat, a menu, the palette), and not because the
    layout changed in another window. */
function justPressedHere(): boolean {
  return document.hasFocus() && navigator.userActivation?.isActive === true
}

/**
 * The panel layout is shared, so opening a chat's terminal in one window also
 * mounts the page in every other window with that chat. One that connected there
 * would take the terminal away, or start another shell. So a window connects by
 * itself only when it was told to (`event`), when it is back from a reload, or
 * when somebody has just pressed something in it and it takes nothing from
 * another screen. Otherwise it says what it knows and waits to be asked.
 */
export function useTerminalPlace(options: {
  host: Host
  router: TerminalOutputRouter
  chat: string | null
  /** The id of the event that opened the page for this chat, if one did. */
  event: number | null
  /** Sessions this browser holds a lease for. */
  held: () => ReadonlySet<string>
}): TerminalPlace & { showHere: () => void } {
  const { host, router, chat, event } = options
  const pressedRef = useRef<boolean | null>(null)
  pressedRef.current ??= justPressedHere()
  const [state, setState] = useState<TerminalPlace>(() =>
    chat === null || (event !== null && !usedEvents.has(event)) || shownByThisWindow(chat) ? at('here') : at('asking'),
  )
  const { place } = state
  const heldRef = useRef(options.held)
  heldRef.current = options.held
  const look = useCallback(async () => {
    const running = terminalsOfChat(await listTerminals(host), chat ?? '', terminalUi(router.outputFunctionId))
    return terminalPlaceOf(running, heldRef.current())
  }, [chat, host, router])
  const settle = useCallback(({ place, movable }: TerminalPlace) => {
    setState((last) => (last.place === place && last.movable === movable ? last : at(place, movable)))
  }, [])

  useEffect(() => {
    if (event === null || usedEvents.has(event)) return
    usedEvents.add(event)
    settle(at('here'))
  }, [event, settle])

  useEffect(() => {
    if (chat === null || place !== 'here') return
    const forget = noteShown(chat)
    // Another window has taken them: let go at once, and offer the way back.
    const onStorage = ({ key, newValue }: StorageEvent) => {
      if (key === showsKey(chat) && newValue !== null && newValue !== windowId()) settle(at('waiting', true))
    }
    window.addEventListener('storage', onStorage)
    return () => {
      window.removeEventListener('storage', onStorage)
      forget()
    }
  }, [chat, place, settle])

  useEffect(() => {
    if (place === 'here') return
    let cancelled = false
    if (place === 'asking') {
      look().then(
        (found) => {
          if (!cancelled) settle(found.free && pressedRef.current ? at('here') : found)
        },
        () => {
          if (!cancelled) settle(at('silent'))
        },
      )
      return () => {
        cancelled = true
      }
    }
    // The other window's shell may only be starting, or have ended.
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'hidden') return
      look().then(
        (found) => {
          if (!cancelled) settle(found)
        },
        () => undefined,
      )
    }, LOOK_AGAIN_MS)
    return () => {
      cancelled = true
      window.clearInterval(timer)
    }
  }, [look, place, settle])

  const showHere = useCallback(() => {
    pressedRef.current = true
    terminalOpenedByHand()
    // What it showed may be old: look first, unless they are known to be here.
    settle(place === 'waiting' ? at('here') : at('asking'))
  }, [place, settle])

  return { ...state, showHere }
}

/**
 * Where a chat's terminals run, for a chat that has no folder of its own:
 * undefined until the worker has answered, null for none.
 */
export function useRunningFolder(options: {
  host: Host
  router: TerminalOutputRouter
  chat: string | null
  needed: boolean
}): string | null | undefined {
  const { host, router, chat, needed } = options
  const [folder, setFolder] = useState<string | null | undefined>(chat === null ? null : undefined)
  useEffect(() => {
    if (!needed || chat === null) return
    let cancelled = false
    listTerminals(host).then(
      (sessions) => {
        if (!cancelled) setFolder(terminalsOfChat(sessions, chat, terminalUi(router.outputFunctionId))[0]?.cwd ?? null)
      },
      () => {
        if (!cancelled) setFolder(null)
      },
    )
    return () => {
      cancelled = true
    }
  }, [chat, host, needed, router])
  return folder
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
