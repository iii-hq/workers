/** The box a page is drawn in, and what a keyboard takes of it. */

export interface Box {
  width: number
  height: number
}

/** More than the bars take of one side of a screen and not of the other. */
const BARS = 100
/**
 * The box a page is laid out for: how it is laid out doesn't depend on a keyboard, or the field that called for one
 * goes away under it, and the keyboard with it. `is`: what the app says it is, which on Apple's is less a keyboard.
 * What only gets lower is taken for one while somebody types (`typing`), and until it has stood so for a moment
 * (`stands`): the field says that it is typed in a moment after or before, and a keyboard takes one to go.
 */
export function laidOut(was: Box, is: Box, typing: boolean, stands: boolean): Box {
  if (stands) return is
  if (is.width === was.width) return is.height < was.height ? was : is
  if (!typing) return is
  // Turned, with the keyboard still there: it is as high as it was wide. Only made narrower, as high as it was.
  const turned = Math.abs(is.width - was.height) < BARS
  return { width: is.width, height: Math.max(is.height, turned ? was.width : was.height) }
}
