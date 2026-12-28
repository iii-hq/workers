import { useEffect, useRef, useState } from 'react'
import { callWorker, problemOf } from '../api/calls'
import type { ItemAnswer, Problem, Talk } from '../types'
import { useItemActions } from './item-actions'
import { useWrites } from './writes'

export interface TalkSoFar {
  talk: Talk[]
  /** Where the part before this one is. */
  earlier: string | null
}

/**
 * The newest part of a conversation after what was loaded before it. A new
 * comment pushes the oldest out of the newest part: it stays. When nothing
 * fits together any more there may be a gap, so it starts again.
 */
export function joinTalk(
  held: TalkSoFar,
  latest: Pick<ItemAnswer, 'talk' | 'earlier'>,
): TalkSoFar {
  const at = held.talk.findIndex(({ id }) => id === latest.talk[0]?.id)
  // Without a part before it the newest one is all there is.
  if (at <= 0 || !latest.earlier)
    return { talk: latest.talk, earlier: latest.earlier ?? null }
  return {
    talk: [...held.talk.slice(0, at), ...latest.talk],
    earlier: held.earlier,
  }
}

export function putBefore(
  held: TalkSoFar,
  part: Pick<ItemAnswer, 'talk' | 'earlier'>,
): TalkSoFar {
  const known = new Set(held.talk.map(({ id }) => id))
  return {
    talk: [...part.talk.filter(({ id }) => !known.has(id)), ...held.talk],
    earlier: part.earlier ?? null,
  }
}

export interface EarlierTalk extends TalkSoFar {
  reading: boolean
  problem: Problem | null
  readEarlier: () => Promise<void>
}

/** The conversation in the service's order, longer at the front on request. */
export function useEarlierTalk(
  worker: string,
  answer: ItemAnswer,
): EarlierTalk {
  const { id } = answer.item
  const [from, setFrom] = useState(answer)
  const [held, setHeld] = useState<TalkSoFar>({
    talk: answer.talk,
    earlier: answer.earlier ?? null,
  })
  const [reading, setReading] = useState(false)
  const [problem, setProblem] = useState<Problem | null>(null)
  const { last } = useWrites(useItemActions().drafts)
  const partsBefore = useRef(0)
  if (answer !== from) {
    setFrom(answer)
    setHeld(joinTalk(held, answer))
  }
  const readBefore = (before: string) =>
    callWorker<ItemAnswer>(worker, 'read', { id, before })

  // An answer edited, resolved or deleted in an earlier part shows only when
  // that part is read again: once something is said, or was done from here.
  const { talk, earlier } = answer
  const { updated_at } = answer.item
  // biome-ignore lint/correctness/useExhaustiveDependencies: these say when
  useEffect(() => {
    if (partsBefore.current === 0 || !earlier) return
    let gone = false
    const readAgain = async () => {
      let so: TalkSoFar = { talk, earlier }
      for (let left = partsBefore.current; left > 0 && so.earlier; left -= 1) {
        so = putBefore(so, await readBefore(so.earlier))
        if (gone) return
      }
      setHeld(so)
    }
    // What was read before stays when it fails.
    readAgain().catch(() => {})
    return () => {
      gone = true
    }
  }, [talk, earlier, updated_at, last])

  const readEarlier = async () => {
    if (!held.earlier || reading) return
    setReading(true)
    setProblem(null)
    try {
      const part = await readBefore(held.earlier)
      partsBefore.current += 1
      setHeld((now) => putBefore(now, part))
    } catch (error) {
      setProblem(problemOf(error))
    }
    setReading(false)
  }
  return { ...held, reading, problem, readEarlier }
}
