/**
 * The text a message shows, and the way between a place in it and a place in
 * the page. Only read, never changed: the console draws it. After T3 Code's
 * `apps/web/src/speech/readAloudHighlight.ts`, see `THIRD_PARTY_NOTICES.md`.
 */

import type { ReplyBlock } from '../lib/streaming-speech'
import type { TextRange } from './align'

/** Text nobody hears: controls, icons, labels the console adds, formulas. */
const SILENT = 'svg, button, [role=button], [aria-hidden=true], .sr-only, .katex, [data-footnote-ref], [data-footnote-backref]'
/** Nor blocks of code, unless somebody wants them read. */
const UNSPOKEN = `${SILENT}, [data-code-block], pre`
/** Buttons the console draws for a file that is named in the text: the name is read. */
const SPOKEN_BUTTON = '.chat-prose-link, .chat-inline-file-button'
/** What is read as one block each. */
export const BLOCK = 'p, li, h1, h2, h3, h4, h5, h6, tr'
/** What keeps its own click. */
const OWN_CLICK = 'a, button, input, textarea, select, summary, label, pre, [role=button], [role=link], [contenteditable=true], .katex'

export interface ShownText {
  value: string
  nodes: Array<{ node: Text; at: number }>
}

const isText = (node: Node): node is Text => node.nodeType === Node.TEXT_NODE

// Keep the rendered words when a row leaves, without retaining its DOM.
// For a row never drawn, its original Markdown still anchors the alignment.
const drawnText = new WeakMap<ReplyBlock, string>()

function shownReply(roots: readonly HTMLElement[], code: boolean, blocks: readonly ReplyBlock[]): ShownText {
  const mounted = new Map(roots.map((root) => [
    root.dataset.replyProse ?? root.closest<HTMLElement>('[data-message-row]')?.dataset.messageRow, root,
  ]))
  const nodes: ShownText['nodes'] = []
  let value = ''
  for (const block of blocks) {
    if (value && !/\s$/.test(value)) value += '\n'
    const root = mounted.get(block.id)
    if (root) {
      const shown = shownText([root], code)
      for (const { node, at } of shown.nodes) nodes.push({ node, at: value.length + at })
      drawnText.set(block, shown.value)
    }
    value += drawnText.get(block) ?? block.text
  }
  return { value, nodes }
}

/** The text of `roots` that can be heard. Blocks and cells stand on lines of their own. */
export function shownText(roots: readonly HTMLElement[], code = false, blocks?: readonly ReplyBlock[]): ShownText {
  if (blocks) return shownReply(roots, code, blocks)
  const silent = code ? SILENT : UNSPOKEN
  const nodes: ShownText['nodes'] = []
  let value = ''
  for (const root of roots) {
    let previous: Element | null = null
    let broke = true
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT, (node) =>
      !isText(node) && (node as Element).matches(silent) && !(node as Element).matches(SPOKEN_BUTTON)
        ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT)
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (!isText(node)) {
        if (node.nodeName === 'BR') broke = true
        continue
      }
      const block = node.parentElement?.closest(`td, th, pre, [data-code-block], ${BLOCK}`) ?? null
      if ((broke || block !== previous) && value && !/\s$/.test(value)) value += '\n'
      broke = false
      previous = block
      nodes.push({ node, at: value.length })
      value += node.data
    }
  }
  return { value, nodes }
}

function pointAt(shown: ShownText, offset: number, end: boolean) {
  for (let index = shown.nodes.length - 1; index >= 0; index--) {
    const { node, at } = shown.nodes[index]
    if (at < offset || (!end && at === offset)) {
      // A missing row has text but no range. Never clamp it onto a neighbour.
      return offset > at + node.length ? null : { node, offset: offset - at }
    }
  }
  return null
}

export function rangeAt(shown: ShownText, { start, end }: TextRange): Range | null {
  const from = pointAt(shown, start, false)
  const to = pointAt(shown, end, true)
  if (!from || !to) return null
  const range = document.createRange()
  range.setStart(from.node, from.offset)
  range.setEnd(to.node, to.offset)
  return range
}

/** The place in the text of a point in the page, or of the first text behind it. */
export function offsetAt(shown: ShownText, node: Node, offset: number): number | null {
  const point = document.createRange()
  point.setStart(node, offset)
  for (const entry of shown.nodes) {
    if (entry.node === node) return entry.at + offset
    if (point.comparePoint(entry.node, 0) > 0) return entry.at
  }
  return null
}

/** The paragraph, list item or table row around a word, without the lists inside it. */
export function blockAround(word: Range): Range | null {
  const block = word.startContainer.parentElement?.closest(BLOCK)
  if (!block) return null
  const range = document.createRange()
  range.selectNodeContents(block)
  const nested = block.querySelector('ul, ol')
  if (nested && !nested.contains(word.startContainer)) {
    if (nested.compareDocumentPosition(word.startContainer) & Node.DOCUMENT_POSITION_PRECEDING) range.setEndBefore(nested)
  }
  return range
}

function caretAt(x: number, y: number): { node: Node; offset: number } | null {
  if ('caretPositionFromPoint' in document) {
    const position = document.caretPositionFromPoint(x, y)
    return position && { node: position.offsetNode, offset: position.offset }
  }
  const range = (document as Document & { caretRangeFromPoint?(x: number, y: number): Range | null }).caretRangeFromPoint?.(x, y)
  return range ? { node: range.startContainer, offset: range.startOffset } : null
}

/** A sentence ends here without a space behind it, in Chinese, Japanese and Arabic; words end as in `align`. */
const SENTENCE_MARK = /[。！？؟]/

/** The word under the pointer, where a click is not somebody else's. */
export function wordUnder(event: MouseEvent): Range | null {
  const target = event.target
  if (!(target instanceof Element) || target.closest(OWN_CLICK) || target.closest(UNSPOKEN)) return null
  const caret = caretAt(event.clientX, event.clientY)
  if (!caret || !isText(caret.node)) return null
  const { data } = caret.node
  let start = caret.offset
  let end = caret.offset
  while (start > 0 && !/\s/.test(data[start - 1]) && !SENTENCE_MARK.test(data[start - 1])) start--
  while (end < data.length && !/\s/.test(data[end]) && !(end > start && SENTENCE_MARK.test(data[end - 1]))) end++
  if (start === end) return null
  const word = document.createRange()
  word.setStart(caret.node, start)
  word.setEnd(caret.node, end)
  // The caret goes to the nearest word, also past the end of a line; only the word itself counts.
  const hit = [...word.getClientRects()].some((box) =>
    event.clientX >= box.left && event.clientX <= box.right && event.clientY >= box.top && event.clientY <= box.bottom)
  return hit ? word : null
}

/** Whether a chat is in front in its pane: the console keeps the ones behind it, unseen. */
const isSeen = (chat: Element): boolean =>
  chat.getClientRects().length > 0 && getComputedStyle(chat).visibility !== 'hidden'

/** Whether it is in one of them. */
export function isChatSeen(sessionId: string): boolean {
  return [...document.querySelectorAll(`[data-chat-session-id="${CSS.escape(sessionId)}"]`)].some(isSeen)
}

/** What shows entry `entryId` of a chat: a row for each of its texts, as `<entry>:<n>`. */
export function entryElements(sessionId: string, entryId: string): HTMLElement[] {
  const own = (row: HTMLElement) => (row.dataset.messageRow ?? '').split(' ')
    .some((id) => id === entryId || id.startsWith(`${entryId}:`))
  // A chat can be open in two panes, each with the rows it is scrolled to: one of them, the one that is seen.
  const drawn = [...document.querySelectorAll(`[data-chat-session-id="${CSS.escape(sessionId)}"]`)].map((chat) => ({
    chat,
    elements: [...chat.querySelectorAll<HTMLElement>('[data-message-row]')]
      .filter(own)
      .flatMap((row) => [...row.querySelectorAll<HTMLElement>('[data-message-role="assistant"] .chat-prose')]),
  })).filter(({ elements }) => elements.length > 0)
  return (drawn.find(({ chat }) => isSeen(chat)) ?? drawn[0])?.elements ?? []
}

/** The one message a selection is in, and where in its text the selection begins. What is selected is read, code too. */
export function selectionPlace(selection: Selection | null): { id: string; elements(): HTMLElement[]; shownFrom: number; code: true } | null {
  if (!selection?.rangeCount) return null
  const range = selection.getRangeAt(0)
  const element = (node: Node) => (node instanceof Element ? node : node.parentElement)
  const prose = element(range.startContainer)?.closest<HTMLElement>('.chat-prose')
  const row = prose?.closest<HTMLElement>('[data-message-row]')
  const id = row?.dataset.messageRow
  const chat = prose?.closest<HTMLElement>('[data-chat-session-id]')
  // Three clicks on the last paragraph end the selection behind the message; one that goes on into another is of neither.
  const end = element(range.endContainer)?.closest('.chat-prose')
  if (!prose || !id || !chat || (end && end !== prose)) return null
  const shownFrom = offsetAt(shownText([prose], true), range.startContainer, range.startOffset)
  if (shownFrom === null) return null
  const elements = () => [...chat.querySelectorAll<HTMLElement>('[data-message-row]')]
    .filter((one) => one.dataset.messageRow === id)
    .flatMap((one) => [...one.querySelectorAll<HTMLElement>('.chat-prose')])
  return { id: `selection ${id}`, elements, shownFrom, code: true }
}
