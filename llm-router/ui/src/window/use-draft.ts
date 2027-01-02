import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useRef, useState } from 'react'
import { type Request, type Revision, write } from './kinds'
import { isSame, NOTHING, step, typed, written } from './versions'

/** The written text of the window: asks, stops, goes back and forth. It sends nothing. */
export function useDraft(iii: Pick<ExtensionIii, 'call'>, request: Request) {
  const [versions, setVersions] = useState(NOTHING)
  const [isWriting, setIsWriting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  /** What happened to the text, also for a screen reader. */
  const [said, setSaid] = useState('')
  // An answer counts only while nothing newer was asked and nobody pressed Stop.
  const asked = useRef(0)
  const shown = versions.all[versions.at]
  const isCurrent = shown !== undefined && isSame(shown.from, request)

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

  const generate = async (change?: Revision['change']) => {
    const mine = ++asked.current
    setIsWriting(true)
    setError(null)
    setSaid('')
    try {
      // A draft from another place must never go to this place's model.
      let revision: Revision | undefined
      if (change && isCurrent && shown.text.trim()) revision = { previous: shown.text, change }
      else if (change === 'style') revision = { change }
      const draft = await write(iii, request, revision)
      if (asked.current !== mine) return
      setVersions((current) => written(current, { ...draft, from: request }))
      setSaid(`Written by ${draft.model}`)
    } catch (failure: unknown) {
      if (asked.current !== mine) return
      setError(errorMessage(failure))
    }
    setIsWriting(false)
  }

  const go = (by: -1 | 1) => {
    setVersions((current) => step(current, by))
    setError(null)
    setSaid(by < 0 ? 'The earlier version is back' : 'The later version is back')
  }

  return {
    /** `null` before there is one; empty when the person has emptied it. */
    text: shown?.text ?? null,
    /** The text on screen was written from what stands in the fields now, so it can be changed. */
    isCurrent,
    canUndo: versions.at > 0,
    canRedo: versions.at < versions.all.length - 1,
    isWriting,
    error,
    said,
    say: setSaid,
    generate,
    stop,
    undo: () => go(-1),
    redo: () => go(1),
    type: (text: string) => {
      setVersions((current) => typed(current, text))
      setSaid('')
    },
    clear: () => {
      stop()
      setVersions(NOTHING)
      setError(null)
      setSaid('')
    },
  }
}
