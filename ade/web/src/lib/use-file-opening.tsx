import { type ReactNode, useId, useRef, useState } from 'react'
import type { FileMentionRef } from './file-mention-token'
import { useOpenMessageFile } from './file-navigation'
import { SeveralFilesError } from './find-chat-file'
import { useIdeSetupNote } from './ide-setup'

/**
 * Open files from one place in a reply, with what to show beside it: what the
 * IDE's setup is doing while the click waits for it, and why it failed.
 * `open` is undefined outside a chat, and never rejects. `onSeveral` hears of
 * several files that fit, instead of an error that names them.
 */
export function useFileOpening(
  onSeveral?: (cause: SeveralFilesError) => void,
): {
  open:
    | ((
        ref: FileMentionRef | null | undefined,
        problem?: string | null,
      ) => Promise<void>)
    | undefined
  feedback: ReactNode
  /** The error's element, for `aria-describedby`. */
  errorId: string | undefined
} {
  const openFile = useOpenMessageFile()
  const [error, setError] = useState<string | null>(null)
  const [opening, setOpening] = useState(false)
  const latest = useRef(0)
  const setupNote = useIdeSetupNote()
  const id = useId()
  const open = async (
    ref: FileMentionRef | null | undefined,
    problem?: string | null,
  ) => {
    const click = ++latest.current
    setError(null)
    setOpening(true)
    let failure: string | null = null
    let several: SeveralFilesError | null = null
    try {
      if (problem) throw new Error(problem)
      if (ref) await openFile?.(ref)
    } catch (cause) {
      if (onSeveral && cause instanceof SeveralFilesError) several = cause
      else
        failure =
          cause instanceof Error
            ? cause.message
            : 'Could not open this file. Try again.'
    }
    // An earlier click that ends now says nothing about the latest one.
    if (click !== latest.current) return
    setOpening(false)
    setError(failure)
    if (several) onSeveral?.(several)
  }
  return {
    open: openFile ? open : undefined,
    errorId: error ? id : undefined,
    feedback: (
      <>
        {opening && setupNote ? (
          <span
            role="status"
            className="ml-2 break-words text-xs text-ink-faint"
          >
            {setupNote}…
          </span>
        ) : null}
        {error ? (
          <span
            id={id}
            role="alert"
            className="ml-2 break-words text-xs text-alert"
          >
            {error}
          </span>
        ) : null}
      </>
    ),
  }
}
