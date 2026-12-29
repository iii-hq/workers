import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useRef, useState } from 'react'
import { type Request, type Revision, write } from './kinds'
import { NOTHING, stepBack, written } from './versions'

/** The written text of the window: asks, stops, and goes back. It sends nothing. */
export function useDraft(iii: Pick<ExtensionIii, 'call'>) {
  const [versions, setVersions] = useState(NOTHING)
  const [model, setModel] = useState<string | null>(null)
  const [isWriting, setIsWriting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  /** What happened to the text, for a screen reader. */
  const [said, setSaid] = useState('')
  // An answer counts only while nothing newer was asked and nobody pressed Stop.
  const asked = useRef(0)

  const stop = () => {
    asked.current += 1
    setIsWriting(false)
  }
  useEffect(
    () => () => {
      asked.current += 1
    },
    [],
  )

  const generate = async (request: Request, change?: Revision['change']) => {
    const mine = ++asked.current
    setIsWriting(true)
    setError(null)
    setSaid('')
    const previous = versions.text
    try {
      const draft = await write(iii, request, change && previous.trim() ? { previous, change } : undefined)
      if (asked.current !== mine) return
      setVersions((current) => written(current, draft.text))
      setModel(draft.model)
      setSaid('Text written')
    } catch (failure: unknown) {
      if (asked.current !== mine) return
      setError(errorMessage(failure))
    }
    setIsWriting(false)
  }

  return {
    text: versions.text,
    canUndo: versions.earlier.length > 0,
    model,
    isWriting,
    error,
    said,
    generate,
    stop,
    type: (text: string) => setVersions((current) => ({ ...current, text })),
    undo: () => {
      setVersions(stepBack)
      setModel(null)
      setError(null)
      setSaid('The earlier version is back')
    },
    clear: () => {
      stop()
      setVersions(NOTHING)
      setModel(null)
      setError(null)
      setSaid('')
    },
  }
}
