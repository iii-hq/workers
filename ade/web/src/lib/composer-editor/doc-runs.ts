// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import type { Fragment, Node as ProseMirrorNode } from '@tiptap/pm/model'
import {
  fenceRun,
  isClosingFence,
  LIST_NODE_NAMES,
  opensInside,
  parseOpeningFence,
} from './line-syntax'
import { MARK_NESTING_ORDER, TIPTAP_TO_MARK } from './mark-names'
import { RICH_TEXT_DELIMITERS, type RichTextMark } from './rich-text'

export function codeBlockSource(
  node: ProseMirrorNode,
  followed: boolean,
): {
  open: string
  content: string
  close: string
} {
  const attrs = node.attrs as Record<string, unknown>
  let fence =
    typeof attrs.fence === 'string' && attrs.fence ? attrs.fence : '```'
  const language = typeof attrs.language === 'string' ? attrs.language : ''
  let close = typeof attrs.close === 'string' ? attrs.close : ''
  const content = node.textContent
  // One blank line of code has no text, so `close` holds it until there is some.
  if (content) close = close.replace(/^\n(?=\n)/, '')
  const { hasInfo = false } = parseOpeningFence(fence + language) ?? {}
  // Use a longer fence when code contains one that would end this block.
  const longest = Math.max(
    0,
    ...content
      .split('\n')
      .filter(
        (line) =>
          isClosingFence(line, fence) || (hasInfo && opensInside(line, fence)),
      )
      .map((line) => /`+/.exec(line)![0].length),
  )
  if (longest > 0) {
    const run = fenceRun(fence)
    fence = fence.slice(0, -run.length) + run[0]!.repeat(longest + 1)
    if (close) close = `\n${fence}`
  }
  // Close before a following block so rebuilding does not absorb it as code.
  if (!close && followed) close = `\n${fence}`
  return { open: `${fence}${language}${content ? '\n' : ''}`, content, close }
}

export function isTrailingLineAfterRule(
  doc: ProseMirrorNode,
  index: number,
): boolean {
  const block = doc.child(index)
  return (
    index === doc.childCount - 1 &&
    index > 0 &&
    block.type.name === 'paragraph' &&
    block.content.size === 0 &&
    doc.child(index - 1).type.name === 'horizontalRule'
  )
}

export interface RichRun {
  kind: 'text' | 'token' | 'break' | 'prefix'
  /** Flat document offset (atoms count 1, markers excluded). */
  flatStart: number
  docLen: number
  /** Markdown length (tokens expand to their source). */
  mdLen: number
  openLen: number
  closeLen: number
  pmPos: number
  mdStart: number
  nodeName?: string
}

// Shared by every caller that serializes the same doc, so it must not be mutated.
export interface RichDocMap {
  readonly value: string
  readonly runs: ReadonlyArray<Readonly<RichRun>>
  readonly docLength: number
}

export function readAtomSource(node: ProseMirrorNode): string {
  const { source } = node.attrs as Record<string, unknown>
  return typeof source === 'string' ? source : ''
}

export interface RichAccumulator {
  runs: RichRun[]
  value: string
  flat: number
  md: number
}

/** A line break; `indent` leads the next line and has no place in the document. */
export function pushBreakRun(
  acc: RichAccumulator,
  position?: number,
  indent = '',
): void {
  const previous = acc.runs[acc.runs.length - 1]
  const pmPos = position ?? (previous ? previous.pmPos + previous.docLen : 1)
  acc.runs.push({
    kind: 'break',
    flatStart: acc.flat,
    docLen: 1,
    mdLen: 1 + indent.length,
    openLen: 0,
    closeLen: 0,
    pmPos,
    mdStart: acc.md,
  })
  acc.value += `\n${indent}`
  acc.flat += 1
  acc.md += 1 + indent.length
}

export function horizontalRuleSource(block: ProseMirrorNode): string {
  const source = (block.attrs as Record<string, unknown>).source
  return typeof source === 'string' && source ? source : '---'
}

// A blank line keeps prose out of a quote or list (lazy continuation) and a dash rule from
// underlining the line above into a setext heading; an empty paragraph already separates them.
export function needsBlankLineBetween(
  blocks: readonly ProseMirrorNode[],
  index: number,
): boolean {
  const previous = blocks[index - 1]!
  const block = blocks[index]!
  const isEmptyParagraph = (node: ProseMirrorNode | undefined) =>
    node?.type.name === 'paragraph' && node.content.size === 0
  if (LIST_NODE_NAMES.has(previous.type.name)) {
    let next = index
    while (isEmptyParagraph(blocks[next])) next += 1
    return blocks[next]?.type.name === 'paragraph'
  }
  if (previous.type.name === 'blockquote') {
    return block.type.name === 'paragraph' && block.content.size > 0
  }
  if (previous.type.name === 'paragraph' && previous.content.size > 0) {
    let next = index
    while (isEmptyParagraph(blocks[next])) next += 1
    const marker = String(blocks[next]?.firstChild?.attrs.marker ?? '')
    if (
      blocks[next]?.type.name === 'orderedList' &&
      Number.parseInt(marker, 10) !== 1
    )
      return true
  }
  return (
    block.type.name === 'horizontalRule' &&
    previous.type.name === 'paragraph' &&
    previous.content.size > 0 &&
    /^-+[ \t]*\r?$/.test(horizontalRuleSource(block))
  )
}

// Blank-line runs own no document characters; offsets clamp to the start of the next block.
export function pushBlankLineRun(acc: RichAccumulator, pmPos: number): void {
  acc.runs.push({
    kind: 'prefix',
    flatStart: acc.flat,
    docLen: 0,
    mdLen: 1,
    openLen: 0,
    closeLen: 0,
    pmPos,
    mdStart: acc.md,
  })
  acc.value += '\n'
  acc.md += 1
}

// Reuse mark normalization for unchanged fragments, not document-relative offsets.
const normalizedInlineContents = new WeakMap<
  Fragment,
  ReturnType<typeof normalizeInlineContent>
>()

function normalizeInlineContent(content: Fragment) {
  const children: ProseMirrorNode[] = []
  content.forEach((child) => {
    if (
      !child.isText ||
      child.marks.some((mark) => mark.type.name === 'code')
    ) {
      children.push(child)
      return
    }
    const text = child.text!
    const start = text.length - text.trimStart().length
    const end = Math.max(start, text.trimEnd().length)
    let offset = 0
    for (const boundary of [start, end, text.length]) {
      if (boundary > offset) children.push(child.cut(offset, boundary))
      offset = boundary
    }
  })
  for (const mark of MARK_NESTING_ORDER) {
    if (mark === 'code') continue
    for (const direction of [1, -1]) {
      let hasContent = false
      for (
        let index = direction === 1 ? 0 : children.length - 1;
        index >= 0 && index < children.length;
        index += direction
      ) {
        const child = children[index]!
        if (
          child.type.name === 'hardBreak' ||
          !child.marks.some((item) => item.type.name === mark)
        ) {
          hasContent = false
        } else if (
          child.isText &&
          !child.marks.some((item) => item.type.name === 'code') &&
          /^\s+$/.test(child.text!)
        ) {
          if (!hasContent)
            children[index] = child.mark(
              child.marks.filter((item) => item.type.name !== mark),
            )
        } else {
          hasContent = true
        }
      }
    }
  }
  const markEnds = new Map<RichTextMark, number>()
  const orderedMarks: RichTextMark[][] = []
  for (let index = children.length - 1; index >= 0; index -= 1) {
    const child = children[index]!
    const marks =
      child.type.name === 'hardBreak'
        ? []
        : child.marks
            .map((mark) => TIPTAP_TO_MARK[mark.type.name])
            .filter((mark): mark is RichTextMark => Boolean(mark))
    for (const mark of MARK_NESTING_ORDER) {
      if (!marks.includes(mark)) markEnds.delete(mark)
      else if (!markEnds.has(mark)) markEnds.set(mark, index)
    }
    orderedMarks[index] = marks.sort(
      (a, b) =>
        // Stars inside a code span are text, so code is always the innermost.
        Number(a === 'code') - Number(b === 'code') ||
        markEnds.get(b)! - markEnds.get(a)! ||
        MARK_NESTING_ORDER.indexOf(a) - MARK_NESTING_ORDER.indexOf(b),
    )
  }
  for (let index = 1; index < orderedMarks.length; index += 1) {
    const marks = orderedMarks[index]!
    const retained: RichTextMark[] = []
    for (const mark of orderedMarks[index - 1]!) {
      if (mark === 'code' || !marks.includes(mark)) break
      retained.push(mark)
    }
    orderedMarks[index] = [
      ...retained,
      ...marks.filter((mark) => !retained.includes(mark)),
    ]
  }
  return { children, orderedMarks }
}

function isBlankLineAt(
  children: readonly ProseMirrorNode[],
  from: number,
): boolean {
  for (let index = from; index < children.length; index += 1) {
    const child = children[index]!
    if (child.type.name === 'hardBreak') return true
    if (!child.isText || child.text!.trim() !== '') return false
  }
  return true
}

/** A place in the document that the text has nothing for. */
function pushEmptyRun(acc: RichAccumulator, pmPos: number): void {
  acc.runs.push({
    kind: 'break',
    flatStart: acc.flat,
    docLen: 1,
    mdLen: 0,
    openLen: 0,
    closeLen: 0,
    pmPos,
    mdStart: acc.md,
  })
  acc.flat += 1
}

const SINGLE_TICK = {
  open: RICH_TEXT_DELIMITERS.code,
  close: RICH_TEXT_DELIMITERS.code,
}

/** What code goes between, so that no backtick in it ends it. */
function codeDelimiters(code: string): typeof SINGLE_TICK {
  // Only one at the edge or a lone one within ends a span of single ones.
  const isEnded =
    code.startsWith('`') || code.endsWith('`') || /[^`]`[^`]/.test(code)
  if (!isEnded) return SINGLE_TICK
  const runs = code.match(/`+/g) ?? []
  const fence = '`'.repeat(Math.max(...runs.map((run) => run.length)) + 1)
  // CommonMark strips one edge space from content that has both.
  const hasSpaces = code.startsWith(' ') && code.endsWith(' ')
  const pad = hasSpaces || code.startsWith('`') || code.endsWith('`') ? ' ' : ''
  return { open: fence + pad, close: pad + fence }
}

export function appendInlineRuns(
  container: ProseMirrorNode,
  contentStart: number,
  acc: RichAccumulator,
  /** What a line after a break in the container starts with. */
  indent = '',
): void {
  const content = container.content
  const cacheable =
    content.childCount > 1 || Boolean(content.firstChild?.marks.length)
  const cached = cacheable ? normalizedInlineContents.get(content) : undefined
  const normalized = cached ?? normalizeInlineContent(content)
  if (cacheable && !cached) normalizedInlineContents.set(content, normalized)
  const { children, orderedMarks } = normalized
  const commonLength = (left: RichTextMark[], right: RichTextMark[]) => {
    let index = 0
    while (index < left.length && left[index] === right[index]) index += 1
    return index
  }
  let code = SINGLE_TICK
  let inlineOffset = 0
  children.forEach((child, index) => {
    const pmPos = contentStart + inlineOffset
    inlineOffset += child.nodeSize
    if (child.type.name === 'hardBreak') {
      // An emptied line would end the list, so it is not written.
      if (indent && isBlankLineAt(children, index + 1)) {
        pushEmptyRun(acc, pmPos)
      } else pushBreakRun(acc, pmPos, indent)
      return
    }
    const marks = orderedMarks[index]!
    const source = child.isText ? child.text! : readAtomSource(child)
    const opening = marks.slice(
      commonLength(marks, orderedMarks[index - 1] ?? []),
    )
    if (opening.includes('code')) {
      // One span can go across text and chips.
      const depth = marks.indexOf('code')
      let span = source
      for (let next = index + 1; next < children.length; next += 1) {
        if (commonLength(marks, orderedMarks[next]!) <= depth) break
        const node = children[next]!
        span += node.isText ? node.text! : readAtomSource(node)
      }
      code = codeDelimiters(span)
    }
    const open = opening
      .map((mark) => (mark === 'code' ? code.open : RICH_TEXT_DELIMITERS[mark]))
      .join('')
    const close = marks
      .slice(commonLength(marks, orderedMarks[index + 1] ?? []))
      .reverse()
      .map((mark) =>
        mark === 'code' ? code.close : RICH_TEXT_DELIMITERS[mark],
      )
      .join('')
    const docLen = child.isText ? source.length : 1
    const mdText = open + source + close
    acc.runs.push({
      kind: child.isText ? 'text' : 'token',
      flatStart: acc.flat,
      docLen,
      mdLen: mdText.length,
      openLen: open.length,
      closeLen: close.length,
      pmPos,
      mdStart: acc.md,
      ...(child.isText ? {} : { nodeName: child.type.name }),
    })
    acc.value += mdText
    acc.flat += docLen
    acc.md += mdText.length
  })
  if (children.length === 0) {
    acc.runs.push({
      kind: 'text',
      flatStart: acc.flat,
      docLen: 0,
      mdLen: 0,
      openLen: 0,
      closeLen: 0,
      pmPos: contentStart,
      mdStart: acc.md,
    })
  }
}
