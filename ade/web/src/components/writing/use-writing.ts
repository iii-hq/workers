import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import {
  afterWriting,
  type History,
  isOwn,
  NO_HISTORY,
  ownWords,
  stepBack,
  stepsBack,
} from './versions'

export interface Ask {
  /**
   * What stood in the box before anything was written, also when a written text
   * stands there now. The person's own words, unless they are changing a text
   * by somebody else.
   */
  own: string
  /** The text to change, and how. Without it a new one is written. */
  revision?: { previous: string; change: 'shorter' | 'again' }
}

export interface Written {
  text: string
  /** The model that wrote it, as `provider::model`. */
  model: string
}

/** Writes a text. An error's message is for the person. */
export type Write = (ask: Ask) => Promise<Written>

type Change = NonNullable<Ask['revision']>['change']

export interface Writing {
  isWriting: boolean
  isLocked: boolean
  /** Whether the text in the box was written for the person and not changed since. */
  isWritten: boolean
  canUndo: boolean
  /** Who wrote it, while `isWritten`. */
  model: string | null
  error: string | null
  /** What happened to the text, for a screen reader. */
  said: string
  /** Whether a text was written. */
  generate: (change?: Change) => Promise<boolean>
  stop: () => void
  /** Whether there is more to undo. */
  undo: () => boolean
}

/** A worker's code in front of its sentence says nothing to a person. */
const sentence = (failure: unknown) =>
  errorMessage(failure).replace(/^[A-Z][A-Z_]+(?: \([^)]*\))?: /, '')

/**
 * Has a text written into a box whose text lives somewhere else, such as in a
 * kept draft that other windows share. It sends nothing, and it writes only
 * when asked. An answer that comes after the text has changed, after Stop or
 * while the box is locked is dropped.
 */
export function useWriting({
  value,
  onChange,
  read,
  locked = false,
  write,
  history: kept,
  onHistory,
}: {
  value: string
  onChange: (text: string) => void
  /** The text as it is kept right now: another window may have changed it, and this one not drawn that yet. */
  read?: () => string
  /** While the text is being sent. */
  locked?: boolean
  write: Write
  /**
   * What Undo needs, kept where the text is, so that it outlives the box. Forget
   * it when the text is sent. Without these it lives as long as the box.
   */
  history?: History
  onHistory?: (history: History) => void
}): Writing {
  const [own, setOwn] = useState(NO_HISTORY)
  const history = kept ?? own
  const setHistory = onHistory ?? setOwn
  const [isWriting, setIsWriting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [said, setSaid] = useState('')
  // An answer counts only while nothing newer was asked, stopped or closed.
  const asked = useRef(0)
  const latest = useRef({ value, locked, history, read })
  useEffect(() => {
    latest.current = { value, locked, history, read }
  })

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
  // A text that was sent is no draft to come back to. Where the history is kept
  // outside, that is for who keeps it: an empty box can still get its text back.
  const isKept = onHistory !== undefined
  const wasLocked = useRef(locked)
  useEffect(() => {
    if (locked) stop()
    else if (wasLocked.current && value.trim() === '') {
      if (!isKept) setHistory(NO_HISTORY)
      setSaid('')
      setError(null)
    }
    wasLocked.current = locked
  }, [locked, value, stop, setHistory, isKept])

  const generate = async (change?: Change) => {
    if (isWriting || locked) return false
    const mine = ++asked.current
    const start = value
    setIsWriting(true)
    setError(null)
    setSaid('')
    try {
      const answer = await write({
        own: ownWords(history, start),
        ...(change && start.trim() !== ''
          ? { revision: { previous: start, change } }
          : {}),
      })
      if (asked.current !== mine) return false
      setIsWriting(false)
      const { current } = latest
      if ((current.read?.() ?? current.value) !== start || current.locked) {
        setError('The text has changed meanwhile, so nothing was put in.')
        return false
      }
      // As a text field gives it back.
      const text = answer.text.replaceAll('\r\n', '\n')
      setHistory(
        afterWriting(current.history, start, { text, model: answer.model }),
      )
      if (text !== start) onChange(text)
      setSaid('Text written')
      return true
    } catch (failure) {
      if (asked.current !== mine) return false
      setError(sentence(failure))
      setIsWriting(false)
      return false
    }
  }

  const undo = () => {
    const back = isWriting || locked ? null : stepBack(history, value)
    if (!back) return false
    setHistory(back.history)
    setError(null)
    setSaid(back.own ? 'Your own text is back' : 'The earlier version is back')
    onChange(back.text)
    return stepsBack(back.history, back.text).length > 0
  }

  const isWritten = !isOwn(history, value)
  return {
    isWriting,
    isLocked: locked,
    isWritten,
    canUndo: stepsBack(history, value).length > 0,
    model: isWritten ? history.written?.model || null : null,
    error,
    said,
    generate,
    stop,
    undo,
  }
}
