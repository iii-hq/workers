/* A text the person writes or has written: Generate, then Shorter, Try again
   and Undo, in one quiet row under the field. It only fills the field, never
   sends it, and Undo leads back to what the person had typed. The commit box
   has the same words in its own status line. */

import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { type MessageVersions, NO_MESSAGE, stepBack, typed, written } from './message-versions'
import type { MessageChange } from './use-commit-message'
import type { Write } from './written-texts'

export interface WrittenText {
  text: string
  type: (text: string) => void
  /** Starts over with this text. */
  reset: (text: string) => void
  /** The field takes no typing meanwhile, so nothing typed is lost. */
  isWriting: boolean
  row: RowProps | null
}

interface RowProps {
  versions: MessageVersions
  isWriting: boolean
  error: string | null
  said: string
  /** The model that wrote what stands in the field. */
  model: string | null
  /** Whether a text was written. */
  generate: (change?: MessageChange) => Promise<boolean>
  stop: () => void
  /** Whether there is more to undo. */
  undo: () => boolean
}

/** Without `write` it is a plain text field's state, and there is no row. */
export function useWrittenText(initial: string, write: Write | undefined): WrittenText {
  const [versions, setVersions] = useState<MessageVersions>({ ...NO_MESSAGE, text: initial })
  const [isWriting, setIsWriting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  /** What happened to the text, for a screen reader. */
  const [said, setSaid] = useState('')
  const [model, setModel] = useState<string | null>(null)
  // An answer counts only while nothing newer was asked, stopped or closed.
  const asked = useRef(0)

  const stop = useCallback(() => {
    asked.current += 1
    setIsWriting(false)
  }, [])
  useEffect(
    () => () => {
      asked.current += 1
    },
    [],
  )
  const reset = useCallback(
    (text: string) => {
      stop()
      setVersions({ ...NO_MESSAGE, text })
      setError(null)
      setSaid('')
      setModel(null)
    },
    [stop],
  )

  const generate = async (change?: MessageChange) => {
    if (write === undefined || isWriting) return false
    const mine = ++asked.current
    setIsWriting(true)
    setError(null)
    setSaid('')
    const { text } = versions
    try {
      const next = await write(change && text.trim() !== '' ? { previous: text, change } : undefined)
      if (asked.current !== mine) return false
      setVersions((current) => written(current, next.text))
      setSaid('Text written')
      setModel(next.model || null)
      setIsWriting(false)
      return true
    } catch (err: unknown) {
      if (asked.current !== mine) return false
      setError(errorMessage(err))
      setIsWriting(false)
      return false
    }
  }

  const undo = () => {
    const back = stepBack(versions)
    setVersions(back)
    setError(null)
    setSaid(back.own ? 'Your own text is back' : 'The earlier version is back')
    setModel(null)
    return back.earlier.length > 0
  }

  return {
    text: versions.text,
    type: (text) => {
      setVersions((current) => typed(current, text))
      setSaid('')
      setModel(null)
    },
    reset,
    isWriting,
    row:
      write === undefined
        ? null
        : { versions, isWriting, error, said, model, generate, stop, undo },
  }
}

export function WrittenTextRow({ versions, isWriting, error, said, model, generate, stop, undo }: RowProps) {
  const { own, earlier } = versions
  /** Back to the field once a text is there, where Enter takes it. Not from
      somewhere the person has gone meanwhile. */
  const ask = async (button: HTMLButtonElement, change?: MessageChange) => {
    const isWritten = await generate(change)
    if (isWritten && button.ownerDocument.activeElement === button) button.form?.querySelector('input')?.focus()
  }
  const link = (label: string, enabled: boolean, onPress: (button: HTMLButtonElement) => void) => (
    <button
      type="button"
      className="shui-commit-link"
      aria-disabled={!enabled || undefined}
      onClick={(event) => {
        if (enabled) onPress(event.currentTarget)
      }}
    >
      {label}
    </button>
  )
  return (
    <div className="shui-written">
      <div className="shui-written-row">
        {/* One button in three states, so that it keeps the focus. */}
        {isWriting
          ? link('Stop', true, stop)
          : own
            ? link('Generate', true, (button) => void ask(button))
            : link('Try again', true, (button) => void ask(button, 'again'))}
        {own ? null : link('Shorter', !isWriting, (button) => void ask(button, 'shorter'))}
        {earlier.length > 0
          ? link(own ? 'Restore draft' : 'Undo', !isWriting, (button) => {
              // The button leaves with the last step, and must not take the focus with it.
              if (!undo()) button.form?.querySelector('input')?.focus()
            })
          : null}
        <span className="shui-written-said" role="status">
          {isWriting ? 'Writing…' : model ? `Written by ${model}` : <span className="shui-sr-only">{said}</span>}
        </span>
      </div>
      {error === null ? null : (
        <p className="shui-written-error" role="alert">
          {error}
        </p>
      )}
    </div>
  )
}
