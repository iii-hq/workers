import type { FilesAnswer, ItemAnswer } from '../types'
import type { OpenWrite } from './open-writes'

/** With the threads only the code tab has, and the newer reading of each. */
export function withThreads(
  answer: ItemAnswer,
  code: FilesAnswer | undefined,
): ItemAnswer {
  if (!code) return answer
  const newer = code.read_at > answer.read_at
  const known = new Set(answer.talk.map(({ id }) => id))
  const inCode = new Map(code.threads.map((one) => [one.id, one]))
  return {
    ...answer,
    talk: [
      ...code.threads.filter(({ id }) => !known.has(id)),
      ...answer.talk.map((one) => (newer && inCode.get(one.id)) || one),
    ],
  }
}

/**
 * What can say what became of a write: a reading from after it. An older one,
 * such as another window has, says nothing about it. About a thread, the code
 * tab's own reading counts too.
 */
export function readingAfter(
  { since, about }: OpenWrite,
  latest: ItemAnswer,
  code: FilesAnswer | undefined,
): ItemAnswer | null {
  const isNew =
    latest.read_at > since || (!!about && !!code && code.read_at > since)
  return isNew ? withThreads(latest, code) : null
}
