import type { ClipboardEvent } from 'react'
import {
  CHROME,
  codeFence,
  escapeHtml,
  inlineMarkdown,
  isElement,
  isLineBreak,
  linkAddress,
  pillText,
} from '@/lib/markdown-copy'
import { alignOf, tableToMarkdown } from '@/lib/table-copy'

/*
 * The marked part of a chat as Markdown and as clean HTML. After T3 Code's
 * `markdownClipboard.ts` (see ade/NOTICE), done the other way round: T3 clones
 * the marked nodes and puts lists, quotes and tables back around them; here
 * the whole reply is cloned and what isn't marked is cut away.
 */

const BLOCKS =
  'p, h1, h2, h3, h4, h5, h6, ul, ol, li, blockquote, pre, hr, table, tr, th, td, section, div, figure'

/** Copied whole, however little of it is marked. */
const ATOMS = '[data-markdown-copy], img, hr'

/** On a task's item: what its checkbox, taken out of the copy, says. */
const TASK = 'data-task'

const elementOf = (node: Node): Element | null =>
  isElement(node) ? node : node.parentElement

const blockOf = (node: Node) => node.parentElement?.closest(BLOCKS) ?? null
const cellOf = (node: Node) => node.parentElement?.closest('th, td') ?? null

/** The replies and messages in `part`, without what a worker's page renders. */
const markdownIn = (part: Element): Element[] =>
  [...part.querySelectorAll('[data-markdown]')].filter(
    (markdown) => !markdown.closest('[data-iii-ui]'),
  )

/** The marked words and atoms. A mark often runs on to the start of the next
    block, or over a button: neither counts. */
function markedLeaves(parent: Node, range: Range): Node[] {
  return [...parent.childNodes].flatMap((node) => {
    if (!range.intersectsNode(node)) return []
    if (isElement(node)) {
      if (node.matches(ATOMS)) return [node]
      return node.matches(CHROME) ? [] : markedLeaves(node, range)
    }
    const words = (node.nodeValue ?? '').slice(
      node === range.startContainer ? range.startOffset : 0,
      node === range.endContainer ? range.endOffset : undefined,
    )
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

function blockMarkdown(block: Element): string[] {
  const source = block.getAttribute('data-markdown-copy')
  if (source !== null) return [source]
  if (block.matches(CHROME)) return []
  switch (block.tagName) {
    case 'P':
      return [paragraph(block.childNodes)]
    case 'UL':
    case 'OL':
      return [listMarkdown(block)]
    case 'BLOCKQUOTE':
      return [
        blocksIn(block)
          .join('\n\n')
          .split('\n')
          .map((line) => (line ? `> ${line}` : '>'))
          .join('\n'),
      ]
    case 'PRE': {
      const language = block.closest('[data-language]')
      return [
        codeFence(
          (block.textContent ?? '').replace(/\n$/, ''),
          language?.getAttribute('data-language') ?? '',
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

const KEPT_TAGS =
  'p, h1, h2, h3, h4, h5, h6, ul, ol, li, blockquote, strong, em, del, sup, table, thead, tbody, tfoot, tr, th, td'

const codeHtml = (code: string) => `<pre><code>${escapeHtml(code)}</code></pre>`

function nodeHtml(node: Node): string {
  if (!isElement(node)) {
    // A table cell shows its line breaks as the tag they were written with.
    if (isLineBreak(node) && node.parentElement?.closest('th, td'))
      return '<br>'
    return escapeHtml(node.nodeValue ?? '')
  }
  if (node.hasAttribute('data-markdown-copy')) {
    const words = pillText(node)
    return node.tagName === 'FIGURE' ? codeHtml(words) : escapeHtml(words)
  }
  if (node.matches(CHROME)) return ''
  const tag = node.tagName.toLowerCase()
  switch (tag) {
    case 'br':
    case 'hr':
      return `<${tag}>`
    case 'pre':
      return codeHtml(node.textContent ?? '')
    case 'code':
      return `<code>${escapeHtml(node.textContent ?? '')}</code>`
    case 'img': {
      const src = node.getAttribute('src') ?? ''
      const alt = escapeHtml(node.getAttribute('alt') ?? '')
      return /^https?:/i.test(src)
        ? `<img src="${escapeHtml(src)}" alt="${alt}">`
        : alt
    }
  }
  const content = cleanHtml(node.childNodes)
  if (tag === 'a' || tag === 'button') {
    const href = linkAddress(node)
    // A file's path or a place on this page leads nowhere elsewhere.
    return /^(?:https?|mailto):/i.test(href)
      ? `<a href="${escapeHtml(href)}">${content}</a>`
      : content
  }
  if (!node.matches(KEPT_TAGS)) return content
  const align =
    tag === 'th' || tag === 'td' ? alignOf(node as HTMLTableCellElement) : ''
  const attributes =
    tag === 'table'
      ? ' border="1"'
      : tag === 'li' && node.hasAttribute('value')
        ? ` value="${node.getAttribute('value')}"`
        : align && ` style="text-align:${align}"`
  const task = node.getAttribute(TASK)
  return `<${tag}${attributes}>${task ? `[${task}] ` : ''}${content}</${tag}>`
}

const cleanHtml = (nodes: Iterable<Node>): string =>
  [...nodes].map(nodeHtml).join('')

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
  const sameWords = leaves.every(
    (leaf) => !isElement(leaf) && leaf.parentNode === first.parentNode,
  )
  if (inOneBlock && sameWords) {
    const text = tight.toString()
    return { text, html: escapeHtml(text) }
  }
  const copy = cutOut(markdown, tight)
  // Part of one block is its words: no "#", "-" or ">" in front.
  const block = [...copy.querySelectorAll(BLOCKS)].at(-1)
  if (inOneBlock && block?.matches('p, li, th, td, h1, h2, h3, h4, h5, h6')) {
    return {
      text: paragraph(block.childNodes),
      html: cleanHtml(block.childNodes),
    }
  }
  return {
    text: blocksIn(copy).join('\n\n'),
    html: cleanHtml(copy.childNodes),
  }
}

/**
 * What is marked in a chat, or null when it isn't ours to answer: it begins
 * outside a reply's or message's Markdown, or ends in the words of a row that
 * has none (a function call's output).
 */
export function markedMarkdown(
  selection: Selection | null,
): MarkedMarkdown | null {
  if (selection?.rangeCount !== 1 || selection.isCollapsed) return null
  const range = selection.getRangeAt(0)
  const list = elementOf(range.startContainer)?.closest('[data-message-list]')
  if (!list) return null
  const replies = markdownIn(list).filter((reply) =>
    range.intersectsNode(reply),
  )
  if (!replies[0]?.contains(range.startContainer)) return null

  const endRow = elementOf(range.endContainer)?.closest('[data-message-row]')
  if (endRow && markdownIn(endRow).length === 0) {
    const inRow = document.createRange()
    inRow.setStartBefore(endRow)
    inRow.setEnd(range.endContainer, range.endOffset)
    if (inRow.toString().trim()) return null
  }

  const marked = replies
    .map((reply) => ({ reply, leaves: markedLeaves(reply, range) }))
    .filter(({ leaves }) => leaves.length > 0)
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
    target.closest('input, textarea, [contenteditable="true"]')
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
