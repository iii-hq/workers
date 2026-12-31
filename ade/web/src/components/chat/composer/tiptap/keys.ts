// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import type { Editor } from '@tiptap/core'
import { newlineInCode, splitBlockKeepMarks } from '@tiptap/pm/commands'
import {
  type EditorState,
  NodeSelection,
  Selection,
  TextSelection,
} from '@tiptap/pm/state'
import type { EditorView } from '@tiptap/pm/view'
import { stepCaretAcrossStyledEdge } from '@/lib/composer-editor/caret'
import {
  convertCodeFenceOnEnter,
  exitCodeBlockOnClosingFence,
  exitCodeBlockOnTrailingBlankLines,
  indentCodeBlock,
  indentedNewlineInCodeBlock,
  selectionInOneCodeBlock,
} from '@/lib/composer-editor/code-block'
import { caretLineDirection } from '@/lib/composer-editor/line-direction'
import { splitOrLiftListItem } from '@/lib/composer-editor/list-commands'
import {
  listIndentForTab,
  listOutdentForTab,
} from '@/lib/composer-editor/list-edit-indent'
import { collapseShownMarkdownSource } from '@/lib/composer-editor/markdown-source-edits'
import { isSendEvent, type SendKey } from '@/lib/send-key'
import { isWritingKey } from '../../writing-key'
import { moveToBoundary } from './boundary-keys'
import { applyMarkdownEdit, markdownSelection } from './draft'
import { hasAncestor } from './input-rules'

/** What the composer around the editor does with a key; true = it took it. */
export interface ComposerKeyHandlers {
  sendKey: SendKey
  submit: () => void
  /** An open menu's keys come first: arrows, Enter, Tab, Escape. */
  menu: (event: KeyboardEvent) => boolean
  /** ↑ and ↓ with nowhere to go in the draft: the queued messages. */
  history: (direction: 'up' | 'down') => boolean
}

/** The new line the caret's block expects. */
function newLine(editor: Editor, view: EditorView): boolean {
  const { state } = view
  const dispatch = (tr: typeof state.tr) => view.dispatch(tr.scrollIntoView())
  if (selectionInOneCodeBlock(state)) {
    return (
      exitCodeBlockOnClosingFence(state, dispatch) ||
      exitCodeBlockOnTrailingBlankLines(view) ||
      indentedNewlineInCodeBlock(state, dispatch) ||
      newlineInCode(state, dispatch)
    )
  }
  if (convertCodeFenceOnEnter(state, dispatch)) return true
  const inItem = editor.isActive('listItem') || editor.isActive('taskItem')
  if (inItem && splitOrLiftListItem(editor, collapseShownMarkdownSource)) {
    return true
  }
  const { $from } = state.selection
  if (
    hasAncestor($from, 'blockquote') &&
    $from.parent.content.size === 0 &&
    editor.commands.lift('blockquote')
  ) {
    return true
  }
  // Shown Markdown source is read first, or each half keeps one delimiter.
  return editor
    .chain()
    .command(collapseShownMarkdownSource)
    .command(({ state: current, dispatch: run }) =>
      splitBlockKeepMarks(current, run),
    )
    .scrollIntoView()
    .run()
}

/** One item is enough: code or words can stand between those selected. */
function selectsListItem({ doc, selection }: EditorState): boolean {
  let found = false
  doc.nodesBetween(selection.from, selection.to, ({ type }) => {
    found ||= type.name === 'listItem' || type.name === 'taskItem'
    return !found
  })
  return found
}

/** Tab nests a list item or indents code; elsewhere it moves the focus. */
function tab(editor: Editor, view: EditorView, back: boolean): boolean {
  if (selectionInOneCodeBlock(view.state)) {
    return indentCodeBlock(view.state, back ? 'out' : 'in', (tr) =>
      view.dispatch(tr),
    )
  }
  if (!selectsListItem(view.state)) return false
  const { value, start, end } = markdownSelection(view.state)
  const edit = (back ? listOutdentForTab : listIndentForTab)(value, start, end)
  if (edit) applyMarkdownEdit(editor, edit)
  // Inside a list Tab never leaves the composer, also with nothing to nest.
  return true
}

function arrow(view: EditorView, event: KeyboardEvent): boolean {
  const { selection, doc, tr } = view.state
  if (!selection.empty) return false
  // In a right-to-left line the start is on the right.
  const back =
    caretLineDirection(view.state) === 'rtl' ? 'ArrowRight' : 'ArrowLeft'
  const direction = event.key === 'ArrowUp' || event.key === back ? -1 : 1
  const horizontal = event.key === 'ArrowLeft' || event.key === 'ArrowRight'
  const edge = (direction < 0 ? Selection.atStart : Selection.atEnd)(doc)
  if (!horizontal && selection.from !== edge.from) return false
  const step = stepCaretAcrossStyledEdge(view.state, direction)
  if (step) {
    view.dispatch(step)
    return true
  }
  const { $from } = selection
  const beside = direction < 0 ? $from.nodeBefore : $from.nodeAfter
  if (!horizontal || !beside?.type.name.startsWith('composer-')) return false
  view.dispatch(
    tr
      .setSelection(
        TextSelection.create(doc, $from.pos + direction * beside.nodeSize),
      )
      .scrollIntoView(),
  )
  return true
}

/** A press on a chip selects it, and a letter would take its place: a file gone
 *  without a word. It goes behind the chip. */
function leaveChip(view: EditorView, event: KeyboardEvent): void {
  const { doc, selection, tr } = view.state
  if (!(selection instanceof NodeSelection) || !selection.node.isInline) return
  if (isWritingKey(event))
    view.dispatch(tr.setSelection(TextSelection.create(doc, selection.to)))
}

export function handleComposerKey(
  editor: Editor,
  view: EditorView,
  event: KeyboardEvent,
  handlers: ComposerKeyHandlers,
): boolean {
  leaveChip(view, event)
  // The Enter that picks an IME candidate belongs to the IME.
  if (event.isComposing || event.keyCode === 229) return event.key === 'Enter'
  if (handlers.menu(event) || moveToBoundary(view, event)) return true
  const plain =
    !event.shiftKey && !event.altKey && !event.metaKey && !event.ctrlKey
  switch (event.key) {
    case 'Enter':
      if (isSendEvent(handlers.sendKey, event)) {
        handlers.submit()
        return true
      }
      return newLine(editor, view)
    case 'Tab':
      if (event.altKey || event.metaKey || event.ctrlKey) return false
      return tab(editor, view, event.shiftKey)
    case 'ArrowUp':
    case 'ArrowDown':
      if (!plain) return false
      if (handlers.history(event.key === 'ArrowUp' ? 'up' : 'down')) return true
      return arrow(view, event)
    case 'ArrowLeft':
    case 'ArrowRight':
      return plain && arrow(view, event)
    default:
      return false
  }
}
