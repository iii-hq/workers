// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import type { Editor, JSONContent } from '@tiptap/core'
import {
  Fragment,
  type Node as ProseMirrorNode,
  type Schema,
  Slice,
} from '@tiptap/pm/model'
import {
  NodeSelection,
  TextSelection,
  type Transaction,
} from '@tiptap/pm/state'
import type { EditorView } from '@tiptap/pm/view'
import { buildTiptapContent } from '@/lib/composer-editor/from-markdown'
import { renumberFollowingItems } from '@/lib/composer-editor/list-commands'
import { collapseShownMarkdownSource } from '@/lib/composer-editor/markdown-source-edits'
import { MARKDOWN_SOURCE_MARK } from '@/lib/composer-editor/rich-text'
import { findComposerTokens } from '@/lib/composer-editor/tokens'
import { markAsClipboardEdit } from '@/lib/composer-editor/undo-grouping'
import {
  isInCode,
  isInCodeBlock,
  isSelectionInInlineCode,
  pastesIntoCode,
} from './code-position'
import { type DraftChip, insertChips, withChips } from './draft'
import { hasAncestor } from './input-rules'
import { listToPaste } from './paste-list'

/** The plain text of a paste or drop. A leading BOM is not content. */
export function pastedText(data: Pick<DataTransfer, 'getData'>): string {
  return data
    .getData('text/plain')
    .replace(/^\uFEFF/, '')
    .replace(/\r\n?/g, '\n')
}

const PASTED = 'composerPasted'

/** Whether it put in text from the clipboard or a drop, which nobody typed. */
export function isPasted(tr: Transaction): boolean {
  return tr.getMeta(PASTED) === true
}

function listJsonAtCaret(
  editor: Editor,
  blocks: JSONContent[],
): JSONContent | undefined {
  const { $from } = editor.state.selection
  if ($from.parentOffset !== 0 || $from.depth < 3) return undefined
  const item = $from.node(-1)
  if (!['listItem', 'taskItem'].includes(item.type.name)) return undefined
  return listToPaste(blocks, $from.node(-2), item)
}

/** The node for a text that is one closed code block and nothing else. */
function closedCodeBlock(schema: Schema, text: string): ProseMirrorNode | null {
  const [block, ...more] = buildTiptapContent(
    text.replace(/\n$/, ''),
  ) as JSONContent[]
  return more.length === 0 && block?.type === 'codeBlock' && block.attrs?.close
    ? schema.nodeFromJSON(block)
    : null
}

/**
 * Insert `text` at the caret as one undo step, read the way a draft is:
 * lists, code blocks and tokens become what they look like in the composer.
 * Into code it goes as it is. With `newLineAt` it gets a line of its own at
 * that place between two blocks. Files' `chips` go to their offsets in `text`
 * once all of it is read: in pieces, a quote or list would take in the lines
 * after it. With `sameLine` a sign at its start is no list: it goes on behind
 * words. `pasted`: nobody typed it (`isPasted`).
 */
export function insertDraftText(
  editor: Editor,
  text: string,
  {
    newLineAt,
    chips = [],
    sameLine = false,
    pasted = false,
  }: {
    newLineAt?: number
    chips?: DraftChip[]
    sameLine?: boolean
    pasted?: boolean
  } = {},
): void {
  if (!text) {
    insertChips(
      editor,
      chips.map((chip) => chip.id),
      'caret',
    )
    return
  }
  const { view } = editor
  const { selection, schema, doc } = view.state
  const ownLine = newLineAt !== undefined
  const $from = ownLine ? doc.resolve(newLineAt) : selection.$from
  const source = schema.marks[MARKDOWN_SOURCE_MARK]
  // Inline code is one line, and a backtick would end it.
  const inlineCode =
    !ownLine && !text.includes('`') && isSelectionInInlineCode(view.state)
  const literal =
    !ownLine &&
    (isInCodeBlock(view.state) ||
      inlineCode ||
      (!text.includes('\n') &&
        chips.length === 0 &&
        // Shown Markdown source is read when the caret leaves it.
        (isInCode(view.state) ||
          (source?.isInSet($from.marks()) &&
            findComposerTokens(text).length === 0))))
  if (literal) {
    view.dispatch(
      markAsClipboardEdit(
        view.state.tr.insertText(
          inlineCode ? text.replace(/\r\n?|\n/g, ' ') : text,
          selection.from,
          selection.to,
        ),
        'paste',
      )
        .setMeta(PASTED, pasted)
        .scrollIntoView(),
    )
    // A file has no place in code: it goes behind it.
    insertChips(
      editor,
      chips.map((chip) => chip.id),
      'caret',
    )
    return
  }
  const nested = ['listItem', 'taskItem', 'blockquote'].some((name) =>
    hasAncestor($from, name),
  )
  const read = (options?: { blocks: boolean }): JSONContent[] => {
    const content = buildTiptapContent(text, options) as JSONContent[]
    if (chips.length === 0) return content
    const whole = schema.nodeFromJSON({ type: 'doc', content })
    return withChips(whole, text, chips).toJSON().content
  }
  const list = ownLine || sameLine ? undefined : listJsonAtCaret(editor, read())
  const blocks = read({ blocks: !nested && !sameLine })
  // A list or a quote can't hold a code block, so one that is pasted alone ends it.
  const code =
    nested && !ownLine && !sameLine && chips.length === 0
      ? closedCodeBlock(schema, text)
      : null
  editor
    .chain()
    .command(({ tr }) => {
      markAsClipboardEdit(tr, 'paste').setMeta(PASTED, pasted)
      if (ownLine) {
        tr.insert(newLineAt, schema.nodes.paragraph.create())
        tr.setSelection(TextSelection.create(tr.doc, newLineAt + 1))
      }
      return true
    })
    // Pasted chips and lines would split shown Markdown, so it is read first.
    .command(collapseShownMarkdownSource)
    .command(({ tr }) => {
      if (list) {
        // Open edges join the first item to the caret's item, the last to the rest of it.
        const $at = tr.selection.$from
        const listPos = $at.before(-2)
        const node = schema.nodeFromJSON(list)
        tr.replaceSelection(Slice.maxOpen(Fragment.from(node)))
        if (node.type.name === 'orderedList') {
          renumberFollowingItems(
            tr,
            listPos,
            $at.index(-2),
            String($at.node(-1).attrs.marker),
          )
        }
        return true
      }
      if (code) {
        // Not `deleteSelection`, which takes a list along that is selected whole.
        tr.delete(tr.selection.from, tr.selection.to)
        const { $from, from } = tr.selection
        const { parent, parentOffset } = $from
        if ($from.depth < 4 && parentOffset === 0 && parent.content.size > 0) {
          // Before the first letter it goes above the item, which keeps its marker.
          tr.insert($from.before($from.index(1) === 0 ? 1 : 2), code)
          return true
        }
        // The rest of the caret's line goes on below. `replaceSelection` would
        // take a list with one empty item away.
        const line = schema.nodes.paragraph.create()
        tr.replace(from, from, new Slice(Fragment.from([code, line]), 0, 1))
        const below = from + $from.depth + code.nodeSize + 1
        tr.setSelection(TextSelection.create(tr.doc, below))
        return true
      }
      const nodes = blocks.map((block) => schema.nodeFromJSON(block))
      // Open paragraph edges join the caret's line and the text after it, as typed lines do.
      const open = (node: ProseMirrorNode) =>
        node.type.name === 'paragraph' ? 1 : 0
      tr.replaceSelection(
        new Slice(
          Fragment.from(nodes),
          open(nodes[0]),
          open(nodes[nodes.length - 1]),
        ),
      )
      return true
    })
    .command(({ tr }) => {
      // After a pasted rule the caret moves on, or the next key would replace it.
      const { selection: at } = tr
      if (!(at instanceof NodeSelection) || !at.node.isBlock) return true
      if (!tr.doc.resolve(at.to).nodeAfter?.isTextblock) {
        tr.insert(at.to, schema.nodes.paragraph.create())
      }
      tr.setSelection(TextSelection.create(tr.doc, at.to + 1))
      return true
    })
    .scrollIntoView()
    .run()
}

/**
 * Text from the clipboard. A chip at either end of it keeps a space to the
 * words around it, or the next letter would become part of its token.
 */
export function insertPastedText(editor: Editor, text: string): void {
  const { state } = editor
  const tokens = pastesIntoCode(state) ? [] : findComposerTokens(text)
  const { nodeBefore } = state.selection.$from
  const { nodeAfter } = state.selection.$to
  const touches = nodeBefore && !/\s$/.test(nodeBefore.text ?? '')
  const lead = tokens[0]?.start === 0 && touches ? ' ' : ''
  const spaced = nodeAfter && /^\s/.test(nodeAfter.text ?? '')
  const trail = tokens.at(-1)?.end === text.length && !spaced ? ' ' : ''
  insertDraftText(editor, lead + text + trail, { pasted: true })
}

/** Text dropped from outside the editor; false leaves it to ProseMirror. */
export function dropText(
  editor: Editor,
  view: EditorView,
  event: DragEvent,
): boolean {
  const data = event.dataTransfer
  // Files belong to the pane's drop zone, drags from in here to ProseMirror.
  if (view.dragging || !data || data.files.length > 0) return false
  const text = pastedText(data)
  const at = view.posAtCoords({ left: event.clientX, top: event.clientY })
  if (!text || !at) return false
  const { doc, schema } = view.state
  const $at = doc.resolve(at.pos)
  let { pos } = at
  if (!$at.parent.inlineContent) {
    const isEmptyLine = (node: ProseMirrorNode | null) =>
      node?.type.name === 'paragraph' && node.content.size === 0
    if (isEmptyLine($at.nodeAfter)) pos += 1
    else if (isEmptyLine($at.nodeBefore)) pos -= 1
    else {
      // Between list items no line fits; ProseMirror adds an item there.
      const index = $at.index()
      const { paragraph } = schema.nodes
      if (!$at.parent.canReplaceWith(index, index, paragraph)) return false
      view.focus()
      insertDraftText(editor, text, { newLineAt: pos, pasted: true })
      return true
    }
  }
  editor.commands.setTextSelection(pos)
  view.focus()
  insertPastedText(editor, text)
  return true
}
