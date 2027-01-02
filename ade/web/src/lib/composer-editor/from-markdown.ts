// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { trackDiffHunk } from './diff-hunk'
import {
  continuesListItem,
  findClosingFence,
  type ListLinePrefix,
  listKey,
  parseListPrefix,
  parseOpeningFence,
} from './line-syntax'
import { MARK_NESTING_ORDER, MARK_TO_TIPTAP } from './mark-names'
import { parseInlineMarkdown, type RichTextMark } from './rich-text'
import { COMPOSER_TOKEN_NODE, splitComposerTokens } from './tokens'

type InlineJson = Record<string, unknown>

interface DocLine {
  list: ListLinePrefix | null
  inline: InlineJson[]
}

interface PendingItem {
  prefix: ListLinePrefix
  content: InlineJson[]
  children: PendingList[]
}

interface PendingList {
  key: string
  items: PendingItem[]
}

function listJson(list: PendingList): InlineJson {
  const first = list.items[0]!.prefix
  const items = list.items.map((item) => {
    const content = [
      { type: 'paragraph', content: item.content },
      ...item.children.map((child) => listJson(child)),
    ]
    if (item.prefix.kind === 'task') {
      return {
        type: 'taskItem',
        attrs: {
          checked: item.prefix.checked,
          tick: item.prefix.tick,
          indent: item.prefix.indent,
          markerSpace: item.prefix.markerSpace,
          contentSpace: item.prefix.contentSpace,
        },
        content,
      }
    }
    return {
      type: 'listItem',
      attrs: {
        indent: item.prefix.indent,
        marker: item.prefix.marker,
        space: item.prefix.space,
      },
      content,
    }
  })
  if (first.kind === 'task') return { type: 'taskList', content: items }
  if (first.kind === 'ordered') {
    return {
      type: 'orderedList',
      attrs: { start: Number.parseInt(first.marker, 10) || 1 },
      content: items,
    }
  }
  return { type: 'bulletList', content: items }
}

function textJsonForSpan(
  text: string,
  marks: RichTextMark[],
): Record<string, unknown> {
  const json: Record<string, unknown> = { type: 'text', text }
  if (marks.length > 0) {
    json.marks = [...marks]
      .sort(
        (a, b) => MARK_NESTING_ORDER.indexOf(a) - MARK_NESTING_ORDER.indexOf(b),
      )
      .map((mark) => ({ type: MARK_TO_TIPTAP[mark] }))
  }
  return json
}

/** Keeps literalLength leading characters unstyled so path queries reach file search unchanged. */
export function buildTiptapContent(
  value: string,
  options?: {
    styling?: boolean
    blocks?: boolean
    literalText?: boolean
    literalLength?: number
  },
): Record<string, unknown>[] {
  if (options?.literalText) {
    return value.split('\n').map((line) => ({
      type: 'paragraph',
      ...(line ? { content: [{ type: 'text', text: line }] } : {}),
    }))
  }
  const styling = options?.styling ?? true
  const blockSyntax = styling && (options?.blocks ?? true)
  let sentinel = '\uFFFC'
  for (let codePoint = 0xe000; value.includes(sentinel); codePoint += 1) {
    sentinel = String.fromCodePoint(codePoint)
  }
  const atoms: InlineJson[] = []
  const atomSources: string[] = []
  const literal = value.slice(0, options?.literalLength ?? 0)
  const remainder = value.slice(literal.length)
  const text = splitComposerTokens(remainder)
    .map((segment) => {
      if (segment.type === 'text') return segment.text
      atoms.push({
        type: COMPOSER_TOKEN_NODE,
        attrs: { kind: segment.type, source: segment.source },
      })
      atomSources.push(segment.source)
      return sentinel
    })
    .join('')
  let atomIndex = 0
  const buildInline = (content: string): InlineJson[] => {
    // The composer writes emphasis with `*`, so `_` stays text: pasted `__init__` must not become `**init**`.
    const spans = styling
      ? parseInlineMarkdown(content, false)
      : [{ text: content, marks: [] }]
    const inline: InlineJson[] = []
    for (const span of spans) {
      span.text.split(sentinel).forEach((piece, index) => {
        if (index > 0) {
          const atom = atoms[atomIndex++]!
          inline.push({ ...atom, marks: textJsonForSpan('', span.marks).marks })
        }
        if (piece) inline.push(textJsonForSpan(piece, span.marks))
      })
    }
    return inline
  }
  const buildDocLine = (line: string): DocLine => {
    const parsed = blockSyntax ? parseListPrefix(line) : null
    const content = parsed ? line.slice(parsed.markerLength) : line
    return { list: parsed?.prefix ?? null, inline: buildInline(content) }
  }

  const sourceLines = text.split('\n')
  const entries: (
    | { code: Record<string, unknown> }
    | { rule: string }
    | { heading: { level: number; space: string; inline: InlineJson[] } }
    | { quote: { prefix: string; inline: InlineJson[] } }
    | { line: DocLine }
  )[] = []
  const restoreSources = (line: string) =>
    line.split(sentinel).reduce((joined, piece, index) => {
      if (index === 0) return piece
      atomIndex += 1
      return joined + atomSources[atomIndex - 1]! + piece
    }, '')

  // A hunk looks ahead of the line being built, so its lines get their tokens up front.
  let sourceIndex = 0
  const lineSources = blockSyntax
    ? sourceLines.map((line) =>
        line.replaceAll(sentinel, () => atomSources[sourceIndex++]!),
      )
    : sourceLines
  const inHunk = trackDiffHunk((index) => lineSources[index])
  for (let index = 0; index < sourceLines.length; index += 1) {
    const line = sourceLines[index]!
    if (index === 0 && literal) {
      entries.push({
        line: {
          list: null,
          inline: [textJsonForSpan(literal, []), ...buildInline(line)],
        },
      })
      continue
    }
    if (blockSyntax && inHunk(index)) {
      entries.push({ line: { list: null, inline: buildInline(line) } })
      continue
    }
    const opening = blockSyntax ? parseOpeningFence(line) : null
    const closing = opening
      ? findClosingFence(sourceLines, index, opening)
      : null
    if (!opening || closing === null) {
      if (blockSyntax && /^([-*_])(?:[ \t]*\1){2,}[ \t]*\r?$/.test(line)) {
        entries.push({ rule: line })
        continue
      }
      const heading = blockSyntax
        ? /^(#{1,6})([ \t]+)([^\n]*)$/.exec(line)
        : null
      if (heading) {
        entries.push({
          heading: {
            level: heading[1]!.length,
            space: heading[2]!,
            inline: buildInline(heading[3]!),
          },
        })
        continue
      }
      const quote = blockSyntax ? /^(>[ \t]*)([^\n]*)$/.exec(line) : null
      if (quote)
        entries.push({
          quote: { prefix: quote[1]!, inline: buildInline(quote[2]!) },
        })
      else {
        const above = entries.at(-1)
        const item = above && 'line' in above ? above.line : null
        // A soft line break, as the classic composer writes one in an item.
        if (blockSyntax && item?.list && continuesListItem(line)) {
          item.inline.push(
            { type: 'hardBreak' },
            ...buildInline(line.trimStart()),
          )
        } else entries.push({ line: buildDocLine(line) })
      }
      continue
    }
    const language = restoreSources(opening.language)
    const end = closing < 0 ? sourceLines.length : closing
    const content = sourceLines
      .slice(index + 1, end)
      .map(restoreSources)
      .join('\n')
    // One blank line of code has no text to show for it.
    const blank = content === '' && end === index + 2 ? '\n' : ''
    const close = closing < 0 ? '' : `${blank}\n${sourceLines[closing]}`
    entries.push({
      code: {
        type: 'codeBlock',
        attrs: { language, fence: opening.fence, close },
        ...(content ? { content: [{ type: 'text', text: content }] } : {}),
      },
    })
    index = end
  }

  const blocks: Record<string, unknown>[] = []
  let rootLists: PendingList[] = []
  let stack: { indent: string; list: PendingList; container: PendingList[] }[] =
    []
  const flushLists = () => {
    for (const list of rootLists) blocks.push(listJson(list))
    rootLists = []
    stack = []
  }
  const openList = (container: PendingList[], key: string): PendingList => {
    const list = { key, items: [] }
    container.push(list)
    return list
  }
  let openQuote: { prefix: string; content: InlineJson[][] } | null = null
  const flushQuote = () => {
    if (!openQuote) return
    blocks.push({
      type: 'blockquote',
      attrs: { prefix: openQuote.prefix },
      content: openQuote.content.map((inline) => ({
        type: 'paragraph',
        content: inline,
      })),
    })
    openQuote = null
  }
  const isProseLine = (
    entry: (typeof entries)[number] | undefined,
    empty: boolean,
  ) =>
    entry !== undefined &&
    'line' in entry &&
    !entry.line.list &&
    (entry.line.inline.length === 0) === empty
  for (const [entryIndex, entry] of entries.entries()) {
    if ('quote' in entry) {
      flushLists()
      if (openQuote && openQuote.prefix !== entry.quote.prefix) flushQuote()
      openQuote ??= { prefix: entry.quote.prefix, content: [] }
      openQuote.content.push(entry.quote.inline)
      continue
    }
    // The serializer separates a quote or list from the prose after it with one blank line; it is not an empty paragraph.
    // After a list it precedes any empty paragraphs the user left, so those survive.
    // Markdown reads a numbered item that does not start at 1 straight after a line as more of that line.
    const afterProse =
      isProseLine(entries[entryIndex - 1], false) && isProseLine(entry, true)
    let proseIndex = entryIndex + 1
    if (
      afterProse ||
      (openQuote === null && rootLists.length > 0 && isProseLine(entry, true))
    ) {
      while (isProseLine(entries[proseIndex], true)) proseIndex += 1
    }
    const blockSeparator =
      (openQuote !== null || rootLists.length > 0) &&
      isProseLine(entry, true) &&
      isProseLine(entries[proseIndex], false)
    const next = entries[proseIndex]
    const laterListSeparator =
      afterProse &&
      next !== undefined &&
      'line' in next &&
      next.line.list?.kind === 'ordered' &&
      Number.parseInt(next.line.list.marker, 10) !== 1
    flushQuote()
    if (blockSeparator || laterListSeparator) {
      flushLists()
      continue
    }
    if ('code' in entry) {
      flushLists()
      blocks.push(entry.code)
      continue
    }
    if ('rule' in entry) {
      flushLists()
      blocks.push({ type: 'horizontalRule', attrs: { source: entry.rule } })
      continue
    }
    if ('heading' in entry) {
      flushLists()
      blocks.push({
        type: 'heading',
        attrs: { level: entry.heading.level, space: entry.heading.space },
        content: entry.heading.inline,
      })
      continue
    }
    const line = entry.line
    if (!line.list) {
      flushLists()
      blocks.push({ type: 'paragraph', content: line.inline })
      continue
    }
    const item: PendingItem = {
      prefix: line.list,
      content: line.inline,
      children: [],
    }
    const key = listKey(line.list)
    const indent = line.list.indent
    for (;;) {
      const top = stack[stack.length - 1]
      if (!top) {
        stack.push({
          indent,
          list: openList(rootLists, key),
          container: rootLists,
        })
        continue
      }
      if (top.indent === indent) {
        if (top.list.key !== key) top.list = openList(top.container, key)
        top.list.items.push(item)
        break
      }
      if (top.indent !== '' && !indent.startsWith(top.indent)) {
        if (stack.length > 1) {
          stack.pop()
          continue
        }
        top.indent = indent
        if (top.list.key !== key) top.list = openList(top.container, key)
        top.list.items.push(item)
        break
      }
      const parent = top.list.items[top.list.items.length - 1]
      if (!parent) {
        top.list.items.push(item)
        break
      }
      const list = openList(parent.children, key)
      stack.push({ indent, list, container: parent.children })
      list.items.push(item)
      break
    }
  }
  flushQuote()
  flushLists()
  return blocks
}

export function buildDocJson(
  value: string,
  options?: { styling?: boolean; literalText?: boolean },
) {
  const content = buildTiptapContent(value, options)
  if (content.at(-1)?.type === 'horizontalRule')
    content.push({ type: 'paragraph' })
  return { type: 'doc', content }
}
