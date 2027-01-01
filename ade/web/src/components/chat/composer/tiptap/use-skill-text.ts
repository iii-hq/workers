import { useEffect, useRef, useState } from 'react'
import { getSkill } from '@/lib/backend/directory-prompts'
import { getIiiClient } from '@/lib/iii-client'

/**
 * Reads the text of a skill that was picked behind `:`, and hands it on when
 * the menu is still where it was: whoever wrote on meanwhile, moved the caret
 * or pressed Escape keeps the draft as it is.
 */
export function useSkillText({
  place,
  placeNow,
  insert,
  onFail,
}: {
  /** Where the menu is and what is typed there; empty = closed. */
  place: string
  /** The same out of the editor, which can be ahead of what is drawn. */
  placeNow: () => string
  insert: (text: string) => void
  onFail: (message: string) => void
}): { reading: boolean; read: (id: string) => void } {
  /** The place a text is on its way to. */
  const [target, setTarget] = useState<string | null>(null)
  const latest = useRef({ placeNow, insert, onFail })
  useEffect(() => {
    latest.current = { placeNow, insert, onFail }
  })
  // Raised by whatever ends a reading: coming back to the place doesn't revive it.
  const readings = useRef(0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: a reading ends with its place.
  useEffect(
    () => () => {
      readings.current += 1
      setTarget(null)
    },
    [place],
  )
  const read = (id: string) => {
    readings.current += 1
    const reading = readings.current
    setTarget(place)
    const settle = (act: () => void) => {
      if (readings.current !== reading) return
      setTarget(null)
      if (latest.current.placeNow() === place) act()
    }
    void (async () => {
      const { body } = await getSkill(await getIiiClient(), id)
      if (!body?.trim()) throw new Error('it has no text')
      return body.trim()
    })().then(
      (text) => settle(() => latest.current.insert(text)),
      () =>
        settle(() =>
          latest.current.onFail(
            `The text of ${id} could not be read. What you wrote is as it was.`,
          ),
        ),
    )
  }
  return { reading: target !== null && target === place, read }
}
