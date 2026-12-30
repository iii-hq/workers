// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import {
  Fragment,
  type Node as ProseMirrorNode,
  type ResolvedPos,
} from '@tiptap/pm/model'
import {
  appendInlineRuns,
  codeBlockSource,
  horizontalRuleSource,
  isTrailingLineAfterRule,
  needsBlankLineBetween,
  pushBlankLineRun,
  pushBreakRun,
  type RichAccumulator,
  type RichDocMap,
} from './doc-runs'
import { LIST_ITEM_NODE_NAMES, LIST_NODE_NAMES } from './line-syntax'

function listItemPrefix(item: ProseMirrorNode, empty: boolean): string {
  const attrs = item.attrs as Record<string, unknown>
  const indent = typeof attrs.indent === 'string' ? attrs.indent : ''
  if (item.type.name === 'taskItem') {
    const markerSpace =
      typeof attrs.markerSpace === 'string' ? attrs.markerSpace : ' '
    const contentSpace =
      typeof attrs.contentSpace === 'string'
        ? attrs.contentSpace || (empty ? '' : ' ')
        : empty
          ? ''
          : ' '
    return `${indent}-${markerSpace}[${attrs.checked === true ? attrs.tick : ' '}]${contentSpace}`
  }
  const marker =
    typeof attrs.marker === 'string' && attrs.marker ? attrs.marker : '-'
  const space =
    typeof attrs.space === 'string'
      ? attrs.space || (empty ? '' : ' ')
      : empty
        ? ''
        : ' '
  return `${indent}${marker}${space}`
}

function walkList(
  list: ProseMirrorNode,
  listStart: number,
  acc: RichAccumulator,
): void {
  let itemPos = listStart + 1
  let firstItem = true
  list.content.forEach((item) => {
    if (!firstItem) pushBreakRun(acc)
    firstItem = false
    const itemContentStart = itemPos + 1
    const first = item.firstChild
    // A line that goes on in the item stands under its text, as in the classic
    // composer. A task's `[ ]` belongs to its text.
    let indent = ''
    // A copied slice that starts in a nested list keeps the parent item without its paragraph.
    if (first?.type.name === 'paragraph') {
      const prefix = listItemPrefix(item, first.content.childCount === 0)
      const marker = /^([ \t]*)([-*+]|\d+[.)])([ \t]*)/.exec(prefix)
      if (marker) {
        indent = marker[1]! + ' '.repeat(marker[2]!.length + marker[3]!.length)
      }
      acc.runs.push({
        kind: 'prefix',
        flatStart: acc.flat,
        docLen: 0,
        mdLen: prefix.length,
        openLen: 0,
        closeLen: 0,
        pmPos: itemContentStart + 1,
        mdStart: acc.md,
      })
      acc.value += prefix
      acc.md += prefix.length
    }
    let childPos = itemContentStart
    let firstBlock = true
    item.content.forEach((child) => {
      if (!firstBlock) pushBreakRun(acc)
      firstBlock = false
      if (LIST_NODE_NAMES.has(child.type.name)) {
        walkList(child, childPos, acc)
      } else if (child.type.name === 'paragraph') {
        appendInlineRuns(child, childPos + 1, acc, indent)
      }
      childPos += child.nodeSize
    })
    itemPos += item.nodeSize
  })
}

function appendCodeBlockRun(
  block: ProseMirrorNode,
  pmPos: number,
  followed: boolean,
  acc: RichAccumulator,
): void {
  const { open, content, close } = codeBlockSource(block, followed)
  const mdLen = open.length + content.length + close.length
  acc.runs.push({
    kind: 'text',
    flatStart: acc.flat,
    docLen: content.length,
    mdLen,
    openLen: open.length,
    closeLen: close.length,
    pmPos,
    mdStart: acc.md,
    nodeName: 'codeBlock',
  })
  acc.flat += content.length
  acc.md += mdLen
  acc.value += open + content + close
}

function walkBlockquote(
  quote: ProseMirrorNode,
  quoteStart: number,
  acc: RichAccumulator,
): void {
  const attrs = quote.attrs as Record<string, unknown>
  const prefix = typeof attrs.prefix === 'string' ? attrs.prefix : '> '
  let childPos = quoteStart + 1
  let firstLine = true
  quote.content.forEach((child) => {
    if (!firstLine) pushBreakRun(acc)
    firstLine = false
    acc.runs.push({
      kind: 'prefix',
      flatStart: acc.flat,
      docLen: 0,
      mdLen: prefix.length,
      openLen: 0,
      closeLen: 0,
      pmPos: childPos + 1,
      mdStart: acc.md,
    })
    acc.value += prefix
    acc.md += prefix.length
    if (child.type.name === 'paragraph')
      appendInlineRuns(child, childPos + 1, acc)
    childPos += child.nodeSize
  })
}

export function serializeSelection(
  doc: ProseMirrorNode,
  from: number,
  to: number,
): string {
  const part = selectionAsDoc(doc, from, to)
  const { value } = serializeEditorDoc(part)
  return value.slice(0, copiedLength(doc, to, part))
}

/**
 * How much of `part`, the selection up to `to` as a document, is copied. Where
 * nothing of the last block is selected, the line break before it is, but not
 * its marker.
 */
export function copiedLength(
  doc: ProseMirrorNode,
  to: number,
  part: ProseMirrorNode,
): number {
  const { runs, value } = serializeEditorDoc(part)
  if (!endsBeforeMarkedText(doc.resolve(to))) return value.length
  const lineBreak = runs.filter((run) => run.kind === 'break').at(-1)
  return lineBreak ? lineBreak.mdStart + lineBreak.mdLen : value.length
}

function endsBeforeMarkedText($to: ResolvedPos): boolean {
  const { parent } = $to
  if (!parent.isTextblock || !parent.content.size || $to.parentOffset > 0)
    return false
  return $to.depth > 1 || parent.type.name !== 'paragraph'
}

/** Restores list and quote markers omitted by slices that contain only shared-block content. */
export function selectionAsDoc(
  doc: ProseMirrorNode,
  from: number,
  to: number,
): ProseMirrorNode {
  const slice = doc.slice(from, to)
  const $from = doc.resolve(from)
  let depth = $from.sharedDepth(to)
  let content: Fragment | ProseMirrorNode = slice.content
  if (slice.content.firstChild?.isInline) {
    content = doc.type.schema.nodes.paragraph!.create(null, slice.content)
  } else {
    while (depth > 0) {
      const shared = $from.node(depth)
      content = shared.copy(Fragment.from(content))
      if (!LIST_ITEM_NODE_NAMES.has(shared.type.name)) break
      depth -= 1
    }
  }
  return doc.type.create(null, content)
}

// Docs are immutable, and one keystroke serializes the same doc from the marker
// plugin, onUpdate, and onSelectionUpdate.
const serializedDocs = new WeakMap<ProseMirrorNode, RichDocMap>()

export function serializeEditorDoc(doc: ProseMirrorNode): RichDocMap {
  let map = serializedDocs.get(doc)
  if (!map) {
    map = serializeDoc(doc)
    serializedDocs.set(doc, map)
  }
  return map
}

function serializeDoc(doc: ProseMirrorNode): RichDocMap {
  const acc: RichAccumulator = { runs: [], value: '', flat: 0, md: 0 }
  const blocks: ProseMirrorNode[] = []
  doc.content.forEach((node) => {
    blocks.push(node)
  })

  let pmBlockStart = 0
  blocks.forEach((block, blockIndex) => {
    if (blockIndex > 0 && !isTrailingLineAfterRule(doc, blockIndex))
      pushBreakRun(acc)
    if (blockIndex > 0 && needsBlankLineBetween(blocks, blockIndex)) {
      pushBlankLineRun(acc, pmBlockStart + 1)
    }
    if (LIST_NODE_NAMES.has(block.type.name)) {
      walkList(block, pmBlockStart, acc)
    } else if (block.type.name === 'codeBlock') {
      appendCodeBlockRun(
        block,
        pmBlockStart + 1,
        blockIndex < blocks.length - 1,
        acc,
      )
    } else if (block.type.name === 'blockquote') {
      walkBlockquote(block, pmBlockStart, acc)
    } else if (block.type.name === 'heading') {
      const attrs = block.attrs as Record<string, unknown>
      const level = typeof attrs.level === 'number' ? attrs.level : 1
      const space = typeof attrs.space === 'string' ? attrs.space : ' '
      const prefix = `${'#'.repeat(level)}${space}`
      acc.runs.push({
        kind: 'prefix',
        flatStart: acc.flat,
        docLen: 0,
        mdLen: prefix.length,
        openLen: 0,
        closeLen: 0,
        pmPos: pmBlockStart + 1,
        mdStart: acc.md,
      })
      acc.value += prefix
      acc.md += prefix.length
      appendInlineRuns(block, pmBlockStart + 1, acc)
    } else if (block.type.name === 'horizontalRule') {
      const source = horizontalRuleSource(block)
      acc.runs.push({
        kind: 'prefix',
        flatStart: acc.flat,
        docLen: 0,
        mdLen: source.length,
        openLen: 0,
        closeLen: 0,
        pmPos: pmBlockStart + block.nodeSize,
        mdStart: acc.md,
      })
      acc.value += source
      acc.md += source.length
    } else if (block.type.name === 'paragraph') {
      appendInlineRuns(block, pmBlockStart + 1, acc)
    }
    pmBlockStart += block.nodeSize
  })

  return {
    value: acc.value,
    runs: acc.runs,
    docLength: acc.flat,
  }
}
