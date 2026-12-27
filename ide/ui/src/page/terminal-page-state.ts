import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { canComeBack, listTerminals, type TerminalSummary, terminalsOfChat, terminalUi } from './chat-terminals'
import { workspaceValidate } from './coder'
import { newId } from './new-id'
import { terminalPageKeys } from './terminal-layout'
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
 * What runs in a chat (`running`), for a window that does not show it.
 *
 * `free`: taking them, or starting the first, takes nothing off anybody's screen.
 * Those on a screen can be moved only from the page of another window of this
 * browser (`shownAt`, where that one gets its output): a lease in the storage
 * (`held`) may be older than the last time somebody else showed the terminal.
 */
export function terminalPlaceOf(
  running: readonly TerminalSummary[],
  held: ReadonlySet<string>,
  shownAt: string | null,
): TerminalPlace & { free: boolean } {
  if (running.length === 0) return { ...at('none'), free: true }
  const shown = running.filter((terminal) => !canComeBack(terminal))
  const inOtherWindow = shown.some(
    ({ session_id, output_function_id }) =>
      shownAt !== null && output_function_id === shownAt && held.has(session_id),
  )
  const free = !inOtherWindow && shown.length < running.length
  return { ...at('waiting', free || inOtherWindow), free }
}

/* Which window's page shows a chat's terminals is written down for the whole
   browser, with where that window gets its output. A window knows itself over a
   reload by an id of its own. (A duplicated browser tab starts with a copy of the
   id, and counts as the same window.) */
interface ShownNote {
  window: string
  output: string
}
const WINDOW_ID = 'iii::shell-ui::window-id'
const noteKey = (chat: string) => `iii::shell-ui::terminal-window::${chat}`
let unsavedWindowId: string | null = null

function windowId(): string {
  try {
    const known = window.sessionStorage.getItem(WINDOW_ID)
    if (known) return known
    const id = newId()
    window.sessionStorage.setItem(WINDOW_ID, id)
    return id
  } catch {
    unsavedWindowId ??= newId()
    return unsavedWindowId
  }
}

function parseNote(raw: string | null): ShownNote | null {
  try {
    const note = JSON.parse(raw ?? 'null') as ShownNote | null
    return typeof note?.window === 'string' && typeof note.output === 'string' ? note : null
  } catch {
    return null
  }
}

function readNote(chat: string): ShownNote | null {
  try {
    return parseNote(window.localStorage.getItem(noteKey(chat)))
  } catch {
    return null
  }
}

function writeNote(chat: string, output: string): () => void {
  try {
    window.localStorage.setItem(noteKey(chat), JSON.stringify({ window: windowId(), output }))
  } catch {
    // Full or blocked: after a reload this window asks like any other.
  }
  return () => {
    // Not run by a reload: exactly what the note is kept for.
    if (readNote(chat)?.window === windowId()) window.localStorage.removeItem(noteKey(chat))
  }
}

/** Events that have opened a page. A page every chat shares is given its last
    one again whenever it comes on screen, and that opens nothing. Kept with the
    console, which counts them, and not with this code, which a worker update
    loads anew. */
function usedEvents(): Set<number> {
  const console = window as { __iiiTerminalEvents?: Set<number> }
  console.__iiiTerminalEvents ??= new Set()
  return console.__iiiTerminalEvents
}

/** Somebody is in this window and has just pressed something: the page is on
    screen because of that (its chat, a menu, the palette), and not because the
    layout changed in another window. */
function justPressedHere(): boolean {
  return document.hasFocus() && navigator.userActivation?.isActive === true
}

/**
 * What a look at the running terminals is for.
 *
 * - `see`: nothing was asked of this window.
 * - `open`: somebody pressed something that brought the page on screen, or asked
 *   for a terminal where none ran: only what is free.
 * - `take`: the page was opened for this chat, "Show it here" pressed, or it had
 *   them before a reload: also from another window of this browser.
 * - `another`: a new one beside those that can't be moved.
 */
type Wish = 'see' | 'open' | 'take' | 'another'

/**
 * The panel layout is shared, so opening a chat's terminal in one window also
 * mounts the page in every other window with that chat. One that connected there
 * would take the terminal away, or start another shell. So a window looks at what
 * runs before it connects, and does it only when somebody in it has asked, or
 * when it had them before a reload. Otherwise it says what it knows, and waits.
 */
export function useTerminalPlace(options: {
  host: Host
  router: TerminalOutputRouter
  chat: string | null
  /** The id of the event that opened the page for this chat, if one did. */
  event: number | null
  /** Sessions this browser holds a lease for. */
  held: () => ReadonlySet<string>
  /** Drop what this browser remembers of terminals it can't show any more. */
  startOver: () => void
}): TerminalPlace & {
  showHere: () => void
  /** Where the chat's terminals run: undefined until the worker has answered,
      null for none. */
  folder: string | null | undefined
} {
  const { host, router, chat, event } = options
  const output = router.outputFunctionId
  const [state, setState] = useState<TerminalPlace>(() =>
    at(chat === null ? 'here' : 'asking'),
  )
  const [folder, setFolder] = useState<string | null | undefined>(chat === null ? null : undefined)
  const { place, movable } = state
  const wishRef = useRef<Wish | null>(null)
  // Back from a reload, or reopened: it goes on with what it had, unless somebody
  // else shows that by now.
  if (wishRef.current === null) {
    const back = chat !== null && readNote(chat)?.window === windowId()
    wishRef.current = back ? 'take' : justPressedHere() ? 'open' : 'see'
  }
  const latest = useRef(options)
  latest.current = options

  const look = useCallback(async () => {
    const running = terminalsOfChat(await listTerminals(host), chat ?? '', terminalUi(output))
    // One that has ended keeps its folder too.
    setFolder((last) => running[0]?.cwd ?? last ?? null)
    return terminalPlaceOf(running, latest.current.held(), chat === null ? null : (readNote(chat)?.output ?? null))
  }, [chat, host, output])
  const settle = useCallback(({ place, movable }: TerminalPlace) => {
    setState((last) => (last.place === place && last.movable === movable ? last : at(place, movable)))
  }, [])

  useEffect(() => {
    if (event === null || usedEvents().has(event)) return
    usedEvents().add(event)
    wishRef.current = 'take'
    setState((last) => (last.place === 'here' ? last : at('asking')))
  }, [event])

  useEffect(() => {
    if (chat === null || place !== 'here') return
    const forget = writeNote(chat, output)
    // Another window has taken them: let go at once, and offer the way back.
    const onStorage = ({ key, newValue }: StorageEvent) => {
      const note = key === noteKey(chat) ? parseNote(newValue) : null
      if (note && note.window !== windowId()) settle(at('waiting', true))
    }
    window.addEventListener('storage', onStorage)
    return () => {
      window.removeEventListener('storage', onStorage)
      forget()
    }
  }, [chat, output, place, settle])

  useEffect(() => {
    if (place !== 'asking') return
    let cancelled = false
    look().then(
      (found) => {
        if (cancelled) return
        const wish = wishRef.current ?? 'see'
        const another = wish === 'another' && found.place === 'waiting' && !found.movable
        // Only now: what this browser remembers may have been another window's.
        if (another) latest.current.startOver()
        settle(another || (wish !== 'see' && found.free) || (wish === 'take' && found.movable) ? at('here') : found)
      },
      () => {
        if (!cancelled) settle(at('silent'))
      },
    )
    return () => {
      cancelled = true
    }
  }, [look, place, settle])

  // The notice stays true: the other window's shell may only be starting, or have
  // ended.
  useEffect(() => {
    if (place === 'here' || place === 'asking') return
    let cancelled = false
    const again = () => {
      if (document.visibilityState === 'hidden') return
      look().then(
        (found) => {
          if (cancelled) return
          // The worker answers again: what was asked of this window still holds.
          settle(place === 'silent' && wishRef.current !== 'see' ? at('asking') : found)
        },
        () => undefined,
      )
    }
    // Another window's shell is up: its lease is what moves the terminal here.
    const onStorage = ({ key }: StorageEvent) => {
      if (chat !== null && !movable && key === terminalPageKeys(chat).leases) again()
    }
    const timer = window.setInterval(again, LOOK_AGAIN_MS)
    document.addEventListener('visibilitychange', again)
    window.addEventListener('storage', onStorage)
    return () => {
      cancelled = true
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange', again)
      window.removeEventListener('storage', onStorage)
    }
  }, [chat, look, movable, place, settle])

  const showHere = useCallback(() => {
    wishRef.current = place !== 'waiting' ? 'open' : movable ? 'take' : 'another'
    terminalOpenedByHand()
    settle(at('asking'))
  }, [movable, place, settle])

  return { ...state, showHere, folder }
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
