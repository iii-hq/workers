// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { Extension, Mark as TiptapMark } from '@tiptap/core'
import {
  closeHistory,
  isHistoryTransaction,
  redo,
  redoDepth,
  undo,
  undoDepth,
} from '@tiptap/pm/history'
import type { MarkType, Node as ProseMirrorNode } from '@tiptap/pm/model'
import {
  Plugin,
  PluginKey,
  type Selection,
  type Transaction,
} from '@tiptap/pm/state'
import {
  AddMarkStep,
  RemoveMarkStep,
  ReplaceAroundStep,
  ReplaceStep,
} from '@tiptap/pm/transform'
import { Decoration, DecorationSet, type EditorView } from '@tiptap/pm/view'
import {
  collapseRevealed,
  collapseShownMarkdownSource,
  mapRange,
  normalizeDetached,
  normalizeMarkdownSource,
  rebaseEdit,
} from './markdown-source-edits'
import {
  forEachUnitRun,
  PREVIEW_TAGS,
  regionUnits,
  sourceRegions,
  type TextRange,
  touches,
} from './markdown-source-regions'
import { MARKDOWN_SOURCE_MARK, type RichTextMark } from './rich-text'
import { isPasteTransaction } from './undo-grouping'

const replayKey = new PluginKey('composer-markdown-source-replay')

/**
 * Replays the edit a request carries after the source plugin appended its collapse,
 * in the request's one view update so an IME keeps its preedit. History ignores what
 * is appended to an unrecorded transaction, so the request itself records nothing.
 */
const replayPlugin = new Plugin({
  key: replayKey,
  appendTransaction([request, collapse], _, state) {
    const edit = request?.getMeta(replayKey) as Transaction | undefined
    // Appended transactions otherwise join the previous undo event.
    return edit && collapse
      ? closeHistory(rebaseEdit(state.tr, collapse, edit))
      : null
  },
})

function addsMark(tr: Transaction, type: MarkType): boolean {
  return tr.steps.some((step) => {
    if (step instanceof AddMarkStep) return step.mark.type === type
    if (step instanceof RemoveMarkStep) return false
    if (!(step instanceof ReplaceStep || step instanceof ReplaceAroundStep))
      return true
    let found = false
    step.slice.content.descendants((node) => {
      found ||= type.isInSet(node.marks) !== undefined
      return !found
    })
    return found
  })
}

function previewDecorations(
  doc: ProseMirrorNode,
  type: MarkType,
  hidden: Selection | null,
): Pick<MarkdownSourceState, 'decorations' | 'hasSource'> {
  const regions = sourceRegions(doc, type)
  if (regions.length === 0)
    return { decorations: DecorationSet.empty, hasSource: false }
  const decorations: Decoration[] = []
  for (const region of regions) {
    const hide = hidden !== null && !touches(hidden, region)
    const { text, units } = regionUnits(doc, region)
    const codeTicks = new Set<number>()
    forEachUnitRun(units, (start, end, marks) => {
      for (const name of marks ?? []) {
        if (name !== 'code') {
          decorations.push(
            Decoration.inline(region.from + start, region.from + end, {
              nodeName: PREVIEW_TAGS[name],
            }),
          )
          continue
        }
        // One element holds the ticks and the code, so a right-to-left line
        // keeps both ticks on their own sides of it.
        let from = start
        let to = end
        if (units[from - 1] === null && text[from - 1] === '`') {
          from -= 1
          codeTicks.add(from)
        }
        if (units[to] === null && text[to] === '`') codeTicks.add(to++)
        decorations.push(
          Decoration.inline(region.from + from, region.from + to, {
            nodeName: 'code',
            dir: 'ltr',
          }),
        )
      }
    })
    forEachUnitRun(
      units.map((marks, index) =>
        marks === null && (hide || !codeTicks.has(index)) ? null : [],
      ),
      (start, end, marks) => {
        if (marks !== null) return
        decorations.push(
          Decoration.inline(region.from + start, region.from + end, {
            class: hide
              ? 'composer-rich-marker-hidden'
              : 'composer-rich-marker',
          }),
        )
      },
    )
  }
  return {
    decorations: DecorationSet.create(doc, decorations),
    hasSource: true,
  }
}

type MarkdownSourceState = {
  decorations: DecorationSet
  /** Whether any text has the source mark, so edits without it skip walking the document. */
  hasSource: boolean
  /** From an undo or redo until the next recorded edit; see `normalizeDetached`. */
  detached: boolean
  /** Source `normalizeDetached` revealed, which the history knows as styled text. */
  revealed: TextRange[]
}

export const markdownSourceKey = new PluginKey<MarkdownSourceState>(
  'composer-markdown-source',
)

function markdownSourcePlugin(type: MarkType): Plugin<MarkdownSourceState> {
  let view: EditorView | null = null
  // Rewriting under a held mouse reflows the text, and the browser's next
  // hit-test moves the selection. A click normalizes once the button is
  // released; a drag's range stays as dragged, since showing markers would
  // still move the text under the pointer.
  let mouseSelecting = false
  return new Plugin<MarkdownSourceState>({
    key: markdownSourceKey,
    view(editorView) {
      view = editorView
      // On the window, so ProseMirror's own mouseup handler has placed the selection first.
      const target =
        editorView.dom.ownerDocument.defaultView ?? editorView.dom.ownerDocument
      const release = () => {
        if (!mouseSelecting) return
        mouseSelecting = false
        if (view?.state.selection.empty) {
          view.dispatch(view.state.tr.setSelection(view.state.selection))
        }
      }
      target.addEventListener('mouseup', release)
      // A native drag or a context menu takes the mouseup.
      target.addEventListener('dragstart', release)
      target.addEventListener('contextmenu', release)
      return {
        destroy() {
          target.removeEventListener('mouseup', release)
          target.removeEventListener('dragstart', release)
          target.removeEventListener('contextmenu', release)
          view = null
        },
      }
    },
    state: {
      init: (_, state) => ({
        ...previewDecorations(state.doc, type, null),
        detached: false,
        revealed: [],
      }),
      apply: (tr, old, _, state) => {
        const history = isHistoryTransaction(tr)
        const detached =
          history ||
          (old.detached &&
            !(tr.docChanged && tr.getMeta('addToHistory') !== false))
        const own = tr.getMeta(markdownSourceKey) as TextRange[] | undefined
        const revealed =
          !detached || history
            ? []
            : (own ??
              (tr.docChanged
                ? old.revealed.map((range) => mapRange(tr.mapping, range))
                : old.revealed))
        const redraw =
          (old.hasSource || addsMark(tr, type)) &&
          (tr.docChanged ||
            detached !== old.detached ||
            (detached && tr.selectionSet && !mouseSelecting))
        return {
          ...(redraw
            ? previewDecorations(
                state.doc,
                type,
                detached ? state.selection : null,
              )
            : old),
          detached,
          revealed,
        }
      },
    },
    props: {
      decorations: (state) => markdownSourceKey.getState(state)?.decorations,
      handleDOMEvents: {
        mousedown: (_, event) => {
          mouseSelecting = event.button === 0
          return false
        },
      },
    },
    appendTransaction(transactions, _, state) {
      if (transactions[0]?.getMeta(replayKey)) {
        return collapseRevealed(
          state,
          markdownSourceKey.getState(state)?.revealed ?? [],
        )
      }
      // Rewriting text mid-composition would break the IME's preedit.
      if (view?.composing || mouseSelecting) return null
      // Rewrites appended to an undo or redo join its history step, which leaves
      // the other direction unmapped. The dispatch hook normalizes after it instead.
      if (
        transactions.some(
          (tr) => isHistoryTransaction(tr) || tr.getMeta(markdownSourceKey),
        )
      ) {
        return null
      }
      if (!transactions.some((tr) => tr.docChanged || tr.selectionSet))
        return null
      const source = markdownSourceKey.getState(state)
      if (source?.detached) return normalizeDetached(state, source.revealed)
      // A paste is not typing: the caret ends past the pasted text's closing markers.
      const tr = normalizeMarkdownSource(
        state,
        transactions.some(
          (item) => item.docChanged && !isPasteTransaction(item),
        ),
        source?.hasSource ?? true,
      )
      // With nothing to undo, a recorded rewrite would only add a no-op undo.
      if (tr && undoDepth(state) === 0) tr.setMeta('addToHistory', false)
      return tr
    },
  })
}

/** Keeps source `normalizeDetached` revealed out of what undo, redo and edits see. */
const MarkdownSourceHistoryExtension = Extension.create({
  name: 'composer-markdown-source-history',
  // Runs after undo grouping, so a rebased edit keeps the grouping chosen for it.
  priority: 1,
  dispatchTransaction({ transaction, next }) {
    const { editor } = this
    const revealed = markdownSourceKey.getState(editor.state)?.revealed ?? []
    if (isHistoryTransaction(transaction)) {
      if (revealed.length === 0) {
        next(transaction)
      } else {
        const undoing =
          redoDepth(editor.state.apply(transaction)) > redoDepth(editor.state)
        next(collapseRevealed(editor.state, revealed))
        ;(undoing ? undo : redo)(editor.state, next)
      }
      const source = markdownSourceKey.getState(editor.state)
      const tr = editor.view.composing
        ? null
        : normalizeDetached(editor.state, source?.revealed ?? [])
      if (tr) next(tr)
      return
    }
    const recordedEdit =
      transaction.docChanged &&
      transaction.getMeta('addToHistory') !== false &&
      transaction.getMeta(markdownSourceKey) === undefined
    if (revealed.length === 0 || !recordedEdit) {
      next(transaction)
      return
    }
    next(editor.state.tr.setMeta(replayKey, transaction))
  },
})

export const ComposerMarkdownSourceExtension = TiptapMark.create({
  name: MARKDOWN_SOURCE_MARK,
  // Its shortcuts run ahead of the style marks' own.
  priority: 1001,
  inclusive: false,
  parseHTML() {
    return [{ tag: 'span.composer-markdown-source' }]
  },
  renderHTML() {
    return ['span', { class: 'composer-markdown-source' }, 0]
  },
  addKeyboardShortcuts() {
    // Shown markers are plain text, so toggling a style there would wrap them
    // in another style. Parse the source first and toggle the result.
    const toggle = (name: RichTextMark) => () => {
      const { state } = this.editor
      const { selection } = state
      const touched = sourceRegions(state.doc, this.type).some((region) => {
        if (!touches(selection, region)) return false
        if (!selection.empty) return true
        // Turning a style off just inside its own markers would type into them.
        // Everywhere else Tiptap's own toggle styles the typed text correctly.
        const { units } = regionUnits(state.doc, region)
        const offset = selection.from - region.from
        const [before, after] = [units[offset - 1], units[offset]]
        return (
          (before === null && after?.includes(name) === true) ||
          (after === null && before?.includes(name) === true)
        )
      })
      if (!touched) return false
      return this.editor
        .chain()
        .command(collapseShownMarkdownSource)
        .toggleMark(name)
        .run()
    }
    return {
      'Mod-b': toggle('bold'),
      'Mod-B': toggle('bold'),
      'Mod-i': toggle('italic'),
      'Mod-I': toggle('italic'),
      'Mod-Shift-s': toggle('strike'),
      'Mod-e': toggle('code'),
    }
  },
  addExtensions() {
    return [MarkdownSourceHistoryExtension]
  },
  addProseMirrorPlugins() {
    return [markdownSourcePlugin(this.type), replayPlugin]
  },
})
