/** False in a pane that is there but not displayed, as on a phone: nothing in
 *  it has a size. True where the browser can't say. */
export const isShown = (element: Element | null): boolean =>
  element?.checkVisibility?.() !== false
