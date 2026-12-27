/*
 * Adapted from T3 Code (https://github.com/pingdotgg/t3code), commit
 * 12069eefd707f78eafc27812027c994eea0613cf,
 * packages/shared/src/markdownGithubAlerts.ts.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * Changed here: spaces after the marker are allowed.
 */

export const NOTE_KINDS = [
  'note',
  'tip',
  'important',
  'warning',
  'caution',
] as const
export type NoteKind = (typeof NOTE_KINDS)[number]

interface Node {
  type?: string
  value?: unknown
  data?: { hProperties?: Record<string, unknown> }
  children?: Node[]
}

const MARKER = new RegExp(
  `^\\[!(${NOTE_KINDS.join('|')})\\][ \\t]*(?:\\r?\\n|$)`,
  'i',
)

/** Takes the marker off a quote that starts with one, and keeps its kind. */
function readNote(quote: Node) {
  const paragraph = quote.children?.[0]
  const text = paragraph?.children?.[0]
  if (paragraph?.type !== 'paragraph' || text?.type !== 'text') return
  const marker = MARKER.exec(String(text.value ?? ''))
  if (!marker) return
  const rest = String(text.value).slice(marker[0].length)
  if (rest) {
    text.value = rest
  } else if (paragraph.children?.[1]?.type === 'break') {
    // Two spaces after the marker make its line end a line break.
    paragraph.children.splice(0, 2)
  } else if (marker[0].endsWith('\n') || paragraph.children?.length === 1) {
    paragraph.children?.shift()
    if (!paragraph.children?.length) quote.children?.shift()
  } else {
    // `[!NOTE]*aside*`: something else is on the marker's line.
    return
  }
  quote.data = {
    ...quote.data,
    hProperties: {
      ...quote.data?.hProperties,
      dataNote: marker[1].toLowerCase(),
    },
  }
}

/**
 * GitHub's notes: a quote whose first line is `[!NOTE]`, TIP, IMPORTANT,
 * WARNING or CAUTION and nothing else. They aren't part of GFM, so remark-gfm
 * leaves the marker in the text.
 */
export function remarkNotes() {
  return (tree: Node) => {
    const visit = (node: Node) => {
      node.children?.forEach(visit)
      if (node.type === 'blockquote') readNote(node)
    }
    visit(tree)
  }
}
