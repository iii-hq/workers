import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useState } from 'react'
import { listTerminals, terminalsOfChat, terminalUi } from './chat-terminals'
import { workspaceValidate } from './coder'
import type { TerminalOutputRouter } from './terminal-output-router'
import { terminalOpenedByHand } from './terminal-view'

/**
 * Whether this window shows the chat's terminals.
 *
 * - `here`: it does.
 * - `elsewhere`: another window or device has them on screen.
 * - `none`: nothing runs in this chat, and nobody in this window asked for it.
 * - `asking`: the worker has not answered yet.
 */
export type TerminalPlace = 'here' | 'elsewhere' | 'none' | 'asking'

const windowKey = (chat: string) => `iii::shell-ui::terminal-window::${chat}`

/** This window's own storage: it outlives a reload, and no other window has it. */
function windowStorage(): Storage | null {
  try {
    return window.sessionStorage
  } catch {
    return null
  }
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
}): { place: TerminalPlace; showHere: () => void } {
  const { host, router, chat, opened } = options
  const [place, setPlace] = useState<TerminalPlace>(() =>
    chat === null || opened || windowStorage()?.getItem(windowKey(chat)) ? 'here' : 'asking',
  )
  const showHere = useCallback(() => {
    terminalOpenedByHand()
    setPlace('here')
  }, [])
  useEffect(() => {
    if (opened) setPlace('here')
  }, [opened])

  useEffect(() => {
    if (chat === null || place !== 'here') return
    const store = windowStorage()
    try {
      store?.setItem(windowKey(chat), '1')
    } catch {
      // Full or blocked: after a reload this window asks like any other.
    }
    // Not on a reload, which runs no cleanup: exactly the case it is kept for.
    return () => store?.removeItem(windowKey(chat))
  }, [chat, place])

  useEffect(() => {
    if (chat === null || place !== 'asking') return
    let cancelled = false
    listTerminals(host).then(
      (sessions) => {
        if (cancelled) return
        const running = terminalsOfChat(sessions, chat, terminalUi(router.outputFunctionId))
        if (running.length === 0) setPlace('none')
        else setPlace(running.some(({ status }) => status === 'attached') ? 'elsewhere' : 'here')
      },
      () => {
        if (!cancelled) setPlace('none')
      },
    )
    return () => {
      cancelled = true
    }
  }, [chat, host, place, router])

  return { place, showHere }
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
