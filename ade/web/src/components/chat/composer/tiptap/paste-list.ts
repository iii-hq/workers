// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

import type { JSONContent } from '@tiptap/core'
import type { Node as ProseMirrorNode } from '@tiptap/pm/model'

/**
 * Several lines pasted at the start of a list item continue its list: a pasted list of the same
 * kind gives its items, and plain lines become one item each. Single lines stay inline edits.
 */
export function listToPaste(
  blocks: JSONContent[],
  list: ProseMirrorNode,
  item: ProseMirrorNode,
): JSONContent | undefined {
  const lineItem = (paragraph: JSONContent, index: number): JSONContent => ({
    type: item.type.name,
    attrs:
      index > 0 && item.type.name === 'taskItem'
        ? { ...item.attrs, checked: false }
        : item.attrs,
    content: [paragraph],
  })
  const [first, ...lines] = blocks
  let pasted: JSONContent | undefined
  // Final newlines parse as empty lines after the list; each becomes an item, as after plain lines.
  if (
    first?.type === list.type.name &&
    lines.every((line) => line.type === 'paragraph' && !line.content?.length)
  ) {
    const items =
      indentListItems(first, String(item.attrs.indent ?? '')).content ?? []
    pasted = {
      ...first,
      content: [...items, ...lines.map((line, i) => lineItem(line, i + 1))],
    }
  } else if (blocks.every((block) => block.type === 'paragraph')) {
    pasted = { type: list.type.name, content: blocks.map(lineItem) }
  }
  if (!pasted?.content || pasted.content.length < 2) return undefined
  if (list.type.name !== 'orderedList') return pasted
  // The first item joins the caret's item; the paste numbers the rest and moves their nested items.
  const [head, ...rest] = pasted.content
  return {
    ...pasted,
    content: [
      { ...head, attrs: { ...head?.attrs, marker: item.attrs.marker } },
      ...rest,
    ],
  }
}

/** Item indents are absolute source whitespace, so items pasted into a nested list take its indent. */
function indentListItems(node: JSONContent, indent: string): JSONContent {
  if (!indent) return node
  const isItem = node.type === 'listItem' || node.type === 'taskItem'
  return {
    ...node,
    ...(isItem
      ? {
          attrs: {
            ...node.attrs,
            indent: `${indent}${node.attrs?.indent ?? ''}`,
          },
        }
      : {}),
    ...(node.content
      ? { content: node.content.map((child) => indentListItems(child, indent)) }
      : {}),
  }
}
