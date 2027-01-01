/* What a view of text from a file may draw. A small file can make a very large
   page, and limits for one text do not hold for forty, so everything in a view
   draws from one budget.

   One unit is about one element. It keeps ordinary files quick. A file made to
   be slow can still get past it, and then holds up the page once
   (`PreviewGuard`). */

/** A view. What does not fit waits for a click. */
export const VIEW_COST = 40_000

/** How many items are drawn after the next step: as many as the budget takes,
    and always one more. */
export function nextInView<T>(items: T[], shown: number, costOf: (item: T) => number, budget = VIEW_COST): number {
  let cost = 0
  let at = shown
  while (at < items.length) {
    cost += costOf(items[at])
    if (cost > budget && at > shown) break
    at++
  }
  return at
}

/** How many items are drawn after so many views. What is remembered is the
    views asked for and not the items: a file can change while it is open. */
export function inViews(views: number, next: (shown: number) => number): number {
  let shown = 0
  for (let view = 0; view < views; view++) shown = next(shown)
  return shown
}

/** A formatted text or a frame, whatever is in it: the console draws a text of
    more elements than this as it is written. */
export const PIECE_COST = 1_500

/** Plain text is one element; its length counts a little. */
export const textCost = (chars: number) => 1 + Math.ceil(chars / 100)

/** Terminal text: every change of colour begins an element. */
export const terminalCost = (text: string) => textCost(text.length) + count(text, '\u001b')

/** Code in colours: at most an element for every character and two for every
    line, which any line ending begins. */
export const codeCost = (code: string) => 2 + code.length + 2 * (count(code, '\n') + count(code, '\r') - count(code, '\r\n') + 1)

/** Markdown: the parser's time grows with the square of the length at worst. */
export const markdownCost = (text: string) => PIECE_COST + Math.ceil(withoutPictures(text).length ** 2 / 6_000)

/** Where the bytes of a picture begin that was pasted into a text, as Colab
    saves one: the console does not parse them, and as plain text they would
    push the rest away. */
const PICTURE_START = /data:image\/(?:png|jpe?g|gif|webp);base64,/gi
const isBase64 = (code: number) =>
  (code >= 97 && code <= 122) || (code >= 65 && code <= 90) || (code >= 47 && code <= 57) || code === 43 || code === 61

export function withoutPictures(text: string): string {
  let short = ''
  let from = 0
  for (const start of text.matchAll(PICTURE_START)) {
    const first = start.index + start[0].length
    // No pattern: one runs out of memory at some millions of characters.
    let end = first
    while (end < text.length && isBase64(text.charCodeAt(end))) end++
    if (end - first < 100) continue
    short += `${text.slice(from, first)}…`
    from = end
  }
  return short + text.slice(from)
}

export function count(text: string, part: string): number {
  let found = 0
  for (let at = text.indexOf(part); at !== -1; at = text.indexOf(part, at + part.length)) found++
  return found
}
