import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { afterWriting, type Earlier, kept, stepBack } from './versions'

/** A text that was written before, and what to do with it. */
export interface Revision {
  previous: string
  change: 'shorter' | 'again'
}

export interface Written {
  text: string
  /** The model that wrote it, as `provider::model`. */
  model: string
}

/** Writes a text, or changes `revision`. An error's message is for the person. */
export type Write = (revision?: Revision) => Promise<Written>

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
  generate: (change?: Revision['change']) => Promise<boolean>
  stop: () => void
  /** Whether there is more to undo. */
  undo: () => boolean
}

/**
 * Has a text written into a box whose text lives somewhere else, such as in a
 * kept draft that other windows share. It sends nothing, and it writes only
 * when asked. An answer that comes after the text has changed, after Stop or
 * while the box is locked is dropped.
 */
export function useWriting({
  value,
  onChange,
  locked = false,
  write,
}: {
  value: string
  onChange: (text: string) => void
  /** While the text is being sent. */
  locked?: boolean
  write: Write
}): Writing {
  const [written, setWritten] = useState<Written | null>(null)
  const [earlier, setEarlier] = useState<Earlier>([])
  const [isWriting, setIsWriting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [said, setSaid] = useState('')
  // An answer counts only while nothing newer was asked, stopped or closed.
  const asked = useRef(0)
  const latest = useRef({ value, locked })
  useEffect(() => {
    latest.current = { value, locked }
  }, [value, locked])

  const own = written?.text !== value
  const now = { text: value, own }
  const before = kept(earlier, now)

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
  // Sent texts are no drafts to come back to.
  const wasLocked = useRef(locked)
  useEffect(() => {
    if (locked) stop()
    else if (wasLocked.current && value.trim() === '') {
      setWritten(null)
      setEarlier([])
      setSaid('')
      setError(null)
    }
    wasLocked.current = locked
  }, [locked, value, stop])

  const generate = async (change?: Revision['change']) => {
    if (isWriting || locked) return false
    const mine = ++asked.current
    const start = value
    setIsWriting(true)
    setError(null)
    setSaid('')
    try {
      const answer = await write(
        change && start.trim() !== '' ? { previous: start, change } : undefined,
      )
      // As a text field gives it back.
      const next = { ...answer, text: answer.text.replaceAll('\r\n', '\n') }
      if (asked.current !== mine) return false
      setIsWriting(false)
      if (latest.current.value !== start || latest.current.locked) {
        setError('The text has changed meanwhile, so nothing was put in.')
        return false
      }
      // The same words stay whose they were.
      if (next.text !== start) {
        setEarlier(afterWriting(before, now))
        setWritten(next)
        onChange(next.text)
      }
      setSaid('Text written')
      return true
    } catch (failure) {
      if (asked.current !== mine) return false
      setError(errorMessage(failure))
      setIsWriting(false)
      return false
    }
  }

  const undo = () => {
    const back = isWriting || locked ? null : stepBack(before, now)
    if (!back) return false
    setEarlier(back.earlier)
    setWritten(back.now.own ? null : { text: back.now.text, model: '' })
    setError(null)
    setSaid(
      back.now.own ? 'Your own text is back' : 'The earlier version is back',
    )
    onChange(back.now.text)
    return back.earlier.length > 0
  }

  return {
    isWriting,
    isLocked: locked,
    isWritten: !own,
    canUndo: before.length > 0,
    model: own ? null : written?.model || null,
    error,
    said,
    generate,
    stop,
    undo,
  }
}
