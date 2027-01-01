const ATTRIBUTE = 'data-colors-at-once'

let latest = 0

/**
 * Change the page's colours in one frame. Whatever fades between two colours
 * (a button under the pointer, a chosen row) would otherwise fade from the old
 * theme to the new one, on a page that has changed already. So transitions are
 * off (`index.css`) until the new colours have been drawn: the first frame
 * draws them, and before the second one everything moves again. What only
 * moves, and is no colour, keeps doing so with `data-keeps-moving`.
 */
export function changeColorsAtOnce(change: () => void): void {
  const root = document.documentElement
  latest += 1
  const mine = latest
  root.setAttribute(ATTRIBUTE, '')
  change()
  requestAnimationFrame(() =>
    requestAnimationFrame(() => {
      if (mine === latest) root.removeAttribute(ATTRIBUTE)
    }),
  )
}
