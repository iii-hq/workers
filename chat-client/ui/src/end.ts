/** A list of messages that is at its end stays there, whatever makes it higher or lower. */

/** This close to the end counts as being there. */
const NEAR_END = 60

type List = Pick<HTMLElement, 'scrollHeight' | 'scrollTop' | 'clientHeight'>

export interface Stands {
  /** It is at its end. */
  stick: boolean
  /** How high it was then. */
  room: number
}

export const leftOf = (list: List) => list.scrollHeight - list.scrollTop - list.clientHeight

/**
 * After the list says that it was scrolled. The browser says it, too, when the field under the list grows and nobody
 * moved it: then it goes back to its end.
 */
export function standsAt(list: List, before: Stands): Stands & { back: boolean } {
  const room = list.clientHeight
  if (before.stick && room !== before.room) return { stick: true, room, back: true }
  return { stick: leftOf(list) < NEAR_END, room, back: false }
}
