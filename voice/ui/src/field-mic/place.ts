/** Which boxes get a mic, and where in a box it stands. */

/** The mic's own size, and its distance from the edges of the box. */
export const MIC_SIZE = 28
const INSET = 4
/** A box lower than this has no room for it: a search field, a one-line form field. */
const LEAST_HEIGHT = 40

/**
 * `element`, when a person writes sentences there. Boxes for code, keys and
 * other text where every letter counts turn the spelling check off; the
 * editor's and the terminal's are only a way in for the keyboard.
 */
export function proseField(element: Element | null): HTMLTextAreaElement | null {
  if (!(element instanceof HTMLTextAreaElement)) return null
  if (element.disabled || element.readOnly) return null
  if (element.getAttribute('spellcheck') === 'false') return null
  if (element.closest('.monaco-editor, .xterm, [data-dictation="off"]')) return null
  // The New chat dialog has the composer's mic already.
  if (element.closest('form, [role="dialog"]')?.querySelector('.voice-composer-action')) return null
  return element
}

export interface Place {
  left: number
  top: number
}

/**
 * A corner of the box that nothing else covers, the lower one first; null when
 * there is none, such as for a box that is scrolled away. `isFree` says whether
 * a point of the window shows the box itself.
 */
export function placeIn(
  box: Pick<DOMRect, 'left' | 'right' | 'top' | 'bottom' | 'width' | 'height'>,
  scrollbar: number,
  isFree: (x: number, y: number) => boolean,
): Place | null {
  if (box.height < LEAST_HEIGHT || box.width < MIC_SIZE * 4) return null
  const left = box.right - scrollbar - INSET - MIC_SIZE
  const tops = [box.bottom - INSET - MIC_SIZE, box.top + INSET]
  for (const top of tops) {
    const corners = [[left, top], [left + MIC_SIZE, top], [left, top + MIC_SIZE], [left + MIC_SIZE, top + MIC_SIZE]]
    if (corners.every(([x, y]) => isFree(x, y))) return { left, top }
  }
  return null
}

/** The mic of the page itself, which lies over the box. */
export const FIELD_MIC = '.voice-field-mic'

/** Whether the window shows `field` at a point, under the mic. */
export function showsField(field: Element): (x: number, y: number) => boolean {
  return (x, y) => document.elementsFromPoint(x, y).find((element) => !element.closest(FIELD_MIC)) === field
}
