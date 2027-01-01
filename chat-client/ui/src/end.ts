/** A list of messages that is at its end stays there, whatever makes it higher or lower. */

/** This close to the end counts as being there. */
export const NEAR_END = 60

type List = Pick<HTMLElement, 'scrollHeight' | 'scrollTop' | 'clientHeight'>

export interface Stands {
  /** It is at its end. */
  stick: boolean
  /** How high it was then, and what is in it. */
  room: number
  height: number
  top: number
}

/** Whoever unfolds a text goes on reading where it was cut, not at its end. */
export const unfolds = (target: EventTarget): boolean =>
  target instanceof Element && !!target.closest('.tc-link[aria-expanded="false"]')

export const leftOf = (list: List) => list.scrollHeight - list.scrollTop - list.clientHeight

/**
 * After the list says that it was scrolled. The browser says it, too, when the field under the list grows, and a file or
 * a picture can grow in it before it says so. Then nobody moved it, and it goes back to its end.
 */
export function standsAt(list: List, before: Stands): Stands & { back: boolean } {
  const now = { room: list.clientHeight, height: list.scrollHeight, top: list.scrollTop }
  const grew = now.height !== before.height && now.top >= before.top
  if (before.stick && (now.room !== before.room || grew)) return { ...now, stick: true, back: true }
  return { ...now, stick: leftOf(list) < NEAR_END, back: false }
}
