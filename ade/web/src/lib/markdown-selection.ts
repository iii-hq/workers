import type { ClipboardEvent } from 'react'
import {
  CHROME,
  codeFence,
  inlineMarkdown,
  isElement,
} from '@/lib/markdown-copy'
import { cleanHtml, codeHtml, TASK } from '@/lib/markdown-html'
import { tableToMarkdown } from '@/lib/table-copy'

/*
 * The marked part of a chat as Markdown and as clean HTML. After T3 Code's
 * `markdownClipboard.ts` (see ade/NOTICE), done the other way round: T3 clones
 * the marked nodes and puts lists, quotes and tables back around them; here
 * the whole reply is cloned and what isn't marked is cut away.
 */

const BLOCKS =
  'p, h1, h2, h3, h4, h5, h6, ul, ol, li, blockquote, pre, hr, table, tr, th, td, section, div, figure'

/** The blocks that hold words and no other block (an item can hold both). */
const WORD_BLOCKS = 'p, li, th, td, h1, h2, h3, h4, h5, h6'

/** GitHub's notes are drawn as `[data-markdown-note="warning"]` with a title
    of their own, which stands for the `[!WARNING]` the reply wrote. */
const NOTE_TITLE = '[data-markdown-note-title]'

/** Copied whole, however little of it is marked. */
const ATOMS = `[data-markdown-copy], img, hr, ${NOTE_TITLE}`

/** Around the messages in a chat: who, when, and what can be pressed. */
const AROUND =
  'button, svg, [aria-hidden="true"], [inert], .select-none, .sr-only, .chat-agent-header, .chat-reply-footer-slot'

const elementOf = (node: Node): Element | null =>
  isElement(node) ? node : node.parentElement

const blockOf = (node: Node) => node.parentElement?.closest(BLOCKS) ?? null
const cellOf = (node: Node) => node.parentElement?.closest('th, td') ?? null

/** The Markdown of the messages in `list`, without what a worker's page renders
    and what a Markdown block shows as its finished text: that is in the reply. */
const markdownIn = (list: Element): Element[] =>
  [...list.querySelectorAll('[data-markdown]')].filter(
    (markdown) =>
      !markdown.closest('[data-iii-ui]') &&
      !markdown.parentElement?.closest('[data-markdown]'),
  )

/** The marked part of a text. */
const wordsOf = (text: Node, range: Range): string =>
  (text.nodeValue ?? '').slice(
    text === range.startContainer ? range.startOffset : 0,
    text === range.endContainer ? range.endOffset : undefined,
  )

/** Whether anything of an atom is marked. A mark that ends at its start, or
    begins at its end, touches it and holds nothing of it. */
function isMarked(atom: Element, range: Range): boolean {
  const starts = atom.contains(range.startContainer)
  const ends = atom.contains(range.endContainer)
  if (!starts && !ends) return true
  const inside = range.cloneRange()
  if (!starts) inside.setStart(atom, 0)
  if (!ends) inside.setEnd(atom, atom.childNodes.length)
  return (
    inside.toString() !== '' ||
    inside.cloneContents().querySelector('img') !== null
  )
}

/** The marked words and atoms. A mark often runs on to the start of the next
    block, or over a button: neither counts. */
function markedLeaves(parent: Node, range: Range): Node[] {
  return [...parent.childNodes].flatMap((node) => {
    if (!range.intersectsNode(node)) return []
    if (isElement(node)) {
      if (node.matches(ATOMS)) return isMarked(node, range) ? [node] : []
      return node.matches(CHROME) ? [] : markedLeaves(node, range)
    }
    const words = wordsOf(node, range)
    // In code a line's indentation is part of what is marked.
    const counts = words.trim() || (words && node.parentElement?.closest('pre'))
    return counts ? [node] : []
  })
}

/** From the first leaf to the last; whole rows once two cells are marked. */
function tightRange(range: Range, first: Node, last: Node): Range {
  const tight = document.createRange()
  if (first === range.startContainer && !isElement(first)) {
    tight.setStart(first, range.startOffset)
  } else tight.setStartBefore(first)
  if (last === range.endContainer && !isElement(last)) {
    tight.setEnd(last, range.endOffset)
  } else tight.setEndAfter(last)
  if (cellOf(first) !== cellOf(last)) {
    const [from, to] = [first, last].map((leaf) => cellOf(leaf)?.closest('tr'))
    if (from) tight.setStartBefore(from)
    if (to) tight.setEndAfter(to)
  }
  return tight
}

/** A list item says its number and its checkbox itself, so that both stay
    when the items before it, or the box, are cut away. */
function labelItems(copy: Element): void {
  for (const list of copy.querySelectorAll('ol')) {
    let next = list.start
    for (const item of list.querySelectorAll(':scope > li')) {
      const number = Number(item.getAttribute('value') ?? next)
      item.setAttribute('value', String(number))
      next = number + 1
    }
  }
  for (const box of copy.querySelectorAll<HTMLInputElement>('li input')) {
    box.closest('li')?.setAttribute(TASK, box.checked ? 'x' : ' ')
    box.remove()
  }
}

/** The items the mark begins in after their first block: their own words
    aren't marked, so they lose their marker. */
function itemsBegunBefore(start: Node, copy: Element): Element[] {
  const items: Element[] = []
  for (let node = start; node !== copy && node.parentNode; ) {
    const parent = node.parentNode
    const siblings = [...parent.childNodes]
    const before = siblings.slice(0, siblings.indexOf(node as ChildNode))
    if (
      parent.nodeName === 'LI' &&
      isElement(node) &&
      node.matches(BLOCKS) &&
      before.some((sibling) => sibling.textContent?.trim())
    ) {
      items.push(parent as Element)
    }
    node = parent
  }
  return items
}

/** A copy of `markdown` with only the marked part in it. Everything around that
    part stays, so a list is still a list and a quote a quote. */
function cutOut(markdown: Element, tight: Range): Element {
  const copy = markdown.cloneNode(true) as Element
  const inCopy = (node: Node): Node => {
    if (node === markdown || !node.parentNode) return copy
    const index = [...node.parentNode.childNodes].indexOf(node as ChildNode)
    return inCopy(node.parentNode).childNodes[index]
  }
  const marked = document.createRange()
  marked.setStart(inCopy(tight.startContainer), tight.startOffset)
  marked.setEnd(inCopy(tight.endContainer), tight.endOffset)
  labelItems(copy)
  const begunBefore = itemsBegunBefore(marked.startContainer, copy)

  const rest = document.createRange()
  rest.setStart(marked.endContainer, marked.endOffset)
  rest.setEnd(copy, copy.childNodes.length)
  rest.deleteContents()
  rest.setStart(copy, 0)
  rest.setEnd(marked.startContainer, marked.startOffset)
  rest.deleteContents()

  for (const item of begunBefore) {
    const list = item.parentElement
    list?.before(...item.childNodes)
    item.remove()
    if (list?.childElementCount === 0) list.remove()
  }
  return copy
}

/** Words at the start of a line that would begin a heading, quote, list, rule
    or table once pasted. */
const BLOCK_START =
  /^ {0,3}(?:\d{1,9}(?=[.)](?:\s|$))|(?=#{1,6}(?:\s|$)|>|[-+*](?:\s|$)|=+\s*$|\|?\s*:?-+:?\s*(?:\|[-:|\s]*)?$))/gm

const paragraph = (nodes: Iterable<Node>): string =>
  inlineMarkdown(nodes).trim().replace(BLOCK_START, '$&\\')

function listMarkdown(list: Element): string {
  const items = [...list.children].filter((item) => item.tagName === 'LI')
  const loose = items.some((item) => item.querySelector(':scope > p'))
  const gap = loose ? '\n\n' : '\n'
  return items
    .map((item) => {
      const note = /^user-content-fn-(.+)$/.exec(item.id)?.[1]
      const marker = note
        ? `[^${note}]: `
        : list.tagName === 'OL'
          ? `${item.getAttribute('value')}. `
          : '- '
      const indent = ' '.repeat(note ? 4 : marker.length)
      const task = item.getAttribute(TASK)
      const content = `${task ? `[${task}] ` : ''}${blocksIn(item).join(gap)}`
      return marker + content.replace(/\n(?=[^\n])/g, `\n${indent}`)
    })
    .join(gap)
}

const quoted = (blocks: string[]): string =>
  blocks
    .join('\n')
    .split('\n')
    .map((line) => (line ? `> ${line}` : '>'))
    .join('\n')

function blockMarkdown(block: Element): string[] {
  const source = block.getAttribute('data-markdown-copy')
  if (source !== null) return [source]
  if (block.matches(CHROME)) return []
  const note = block.getAttribute('data-markdown-note')
  if (note) {
    const body = blocksIn(block).join('\n\n')
    return [quoted([`[!${note.toUpperCase()}]`, body])]
  }
  switch (block.tagName) {
    case 'P':
      return [paragraph(block.childNodes)]
    case 'UL':
    case 'OL':
      return [listMarkdown(block)]
    case 'BLOCKQUOTE':
      return [quoted([blocksIn(block).join('\n\n')])]
    case 'PRE': {
      const card = block.closest('[data-code-block], [data-language]')
      return [
        codeFence(
          (block.textContent ?? '').replace(/\n$/, ''),
          // The fence's whole first line, where it says more than a language.
          card?.getAttribute('data-fence') ??
            card?.getAttribute('data-language') ??
            '',
        ),
      ]
    }
    case 'HR':
      return ['---']
    case 'TABLE':
      return [tableToMarkdown(block as HTMLTableElement)]
  }
  const level = /^H([1-6])$/.exec(block.tagName)?.[1]
  if (!level) return blocksIn(block)
  const title = inlineMarkdown(block.childNodes)
    .trim()
    .replace(/\s*\n\s*/g, ' ')
    // A "#" at the end would be read as the heading's closing one.
    .replace(/(^| )(#+)$/, '$1\\$2')
  return [`${'#'.repeat(Number(level))} ${title}`]
}

function blocksIn(parent: Element): string[] {
  const blocks: string[] = []
  let words: Node[] = []
  const endWords = () => {
    blocks.push(paragraph(words))
    words = []
  }
  for (const child of parent.childNodes) {
    if (isElement(child) && child.matches(BLOCKS)) {
      endWords()
      blocks.push(...blockMarkdown(child))
    } else {
      words.push(child)
    }
  }
  endWords()
  return blocks.filter(Boolean)
}

export interface MarkedMarkdown {
  text: string
  html: string
}

/** The marked part of one reply; `alone` when no other reply is marked. */
function markedPart(
  markdown: Element,
  range: Range,
  leaves: Node[],
  alone: boolean,
): MarkedMarkdown {
  const [first, last] = [leaves[0], leaves[leaves.length - 1]]
  const tight = tightRange(range, first, last)
  const inOneBlock = alone && blockOf(first) === blockOf(last)
  if (inOneBlock && blockOf(first)?.tagName === 'PRE') {
    // Without the last line's end, which a terminal would take as Enter.
    const text = tight.toString().replace(/\n$/, '')
    return { text, html: codeHtml(text) }
  }
  const copy = cutOut(markdown, tight)
  const innermost = [...copy.querySelectorAll(BLOCKS)].at(-1)
  if (!inOneBlock || !innermost?.matches(WORD_BLOCKS)) {
    return {
      text: blocksIn(copy).join('\n\n'),
      html: cleanHtml(copy.childNodes),
    }
  }
  // Part of one block is its words: no "#", "-" or ">" in front. With nothing
  // but words in it, or inside one link or one bold, they are left as they are.
  const sameWords = leaves.every(
    (leaf) => !isElement(leaf) && leaf.parentNode === first.parentNode,
  )
  return {
    text: sameWords ? tight.toString() : paragraph(innermost.childNodes),
    html: cleanHtml(innermost.childNodes),
  }
}

/** Whether the reader can see the words and mark them. */
function canBeMarked(element: Element): boolean {
  const { userSelect, webkitUserSelect } = getComputedStyle(element)
  return (
    (userSelect || webkitUserSelect) !== 'none' &&
    element.checkVisibility?.({ visibilityProperty: true }) !== false
  )
}

/** Whether `range` has words in it that are in none of `known` and aren't the
    chat's own. */
function hasWordsBeside(range: Range, known: readonly Element[] = []): boolean {
  const inside = (parent: Element): boolean =>
    [...parent.childNodes].some((node) => {
      if (!range.intersectsNode(node)) return false
      if (isElement(node)) {
        return !node.matches(AROUND) && !known.includes(node) && inside(node)
      }
      return wordsOf(node, range).trim() !== '' && canBeMarked(parent)
    })
  const common = elementOf(range.commonAncestorContainer)
  if (!common || common.closest(AROUND)) return false
  return !known.some((element) => element.contains(common)) && inside(common)
}

/** What is marked, as one range. Firefox makes several of one mark, around
    every button and pill in it; with words between them they are several marks. */
function markedRange(selection: Selection | null): Range | null {
  if (!selection?.rangeCount || selection.isCollapsed) return null
  const range = selection.getRangeAt(0).cloneRange()
  for (let index = 1; index < selection.rangeCount; index++) {
    const next = selection.getRangeAt(index)
    const between = document.createRange()
    between.setStart(range.endContainer, range.endOffset)
    between.setEnd(next.startContainer, next.startOffset)
    if (hasWordsBeside(between)) return null
    range.setEnd(next.endContainer, next.endOffset)
  }
  return range
}

/**
 * What is marked in a chat, or null when the browser should copy it: the mark
 * begins outside a message, or has words in it that are in no message's
 * Markdown (an opened thought, a call's output). Those would be lost here.
 */
export function markedMarkdown(
  selection: Selection | null,
): MarkedMarkdown | null {
  const range = markedRange(selection)
  const list = range
    ? elementOf(range.startContainer)
        ?.closest('[data-message-row]')
        ?.closest('[data-message-list]')
    : null
  if (!range || !list) return null
  const replies = markdownIn(list).filter((reply) =>
    range.intersectsNode(reply),
  )
  if (hasWordsBeside(range, replies)) return null
  const marked = replies
    .map((reply) => ({ reply, leaves: markedLeaves(reply, range) }))
    .filter(({ leaves }) =>
      leaves.some((leaf) => !isElement(leaf) || !leaf.matches(NOTE_TITLE)),
    )
  if (marked.length === 0) return null
  const parts = marked.map(({ reply, leaves }) =>
    markedPart(reply, range, leaves, marked.length === 1),
  )
  return {
    text: parts.map((part) => part.text).join('\n\n'),
    html: parts.map((part) => part.html).join('\n'),
  }
}

/** For the `copy` of a chat's list. A field in it copies its own text. */
export function copyMarkedMarkdown(event: ClipboardEvent): void {
  if (event.defaultPrevented) return
  const { target } = event
  if (
    target instanceof Element &&
    target.closest(
      'input, textarea, [contenteditable]:not([contenteditable="false"])',
    )
  ) {
    return
  }
  const marked = markedMarkdown(document.getSelection())
  if (!marked) return
  event.clipboardData.setData('text/plain', marked.text)
  event.clipboardData.setData(
    'text/html',
    `<meta charset="utf-8">${marked.html}`,
  )
  event.preventDefault()
}
