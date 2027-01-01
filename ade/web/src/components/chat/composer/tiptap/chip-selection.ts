// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { Extension } from '@tiptap/core'
import { type EditorState, Plugin, PluginKey } from '@tiptap/pm/state'
import { Decoration, DecorationSet } from '@tiptap/pm/view'
import { markAsCompositionReplace } from '@/lib/composer-editor/undo-grouping'
import { leaveChip } from './draft'

const ChipSelectionPluginKey = new PluginKey<DecorationSet>(
  'composer-chip-range-selection',
)

/** Highlights chips inside a text selection; their node views draw no native highlight. */
export const ComposerChipSelectionExtension = Extension.create({
  name: 'composer-chip-range-selection',
  addProseMirrorPlugins() {
    return [
      new Plugin<DecorationSet>({
        key: ChipSelectionPluginKey,
        state: {
          init: (_, state) => chipSelectionDecorations(state),
          apply: (tr, old, _, state) =>
            tr.docChanged || tr.selectionSet
              ? chipSelectionDecorations(state)
              : old,
        },
        props: {
          decorations: (state) => ChipSelectionPluginKey.getState(state),
          handleDOMEvents: {
            // Chrome's IME skips deleting a range bounded by a user-select: none chip.
            compositionstart: (view) => {
              // One that was pressed stays; not each input method sends a key first.
              leaveChip(view)
              if (ChipSelectionPluginKey.getState(view.state)?.find().length) {
                view.dispatch(
                  markAsCompositionReplace(view.state.tr.deleteSelection()),
                )
              }
              return false
            },
          },
        },
      }),
    ]
  },
})

function chipSelectionDecorations({
  doc,
  selection,
}: EditorState): DecorationSet {
  if (selection.empty) return DecorationSet.empty
  const decorations: Decoration[] = []
  doc.nodesBetween(selection.from, selection.to, (node, pos) => {
    if (!node.type.name.startsWith('composer-')) return true
    decorations.push(
      Decoration.node(pos, pos + node.nodeSize, {
        class: 'composer-chip-range-selected',
      }),
    )
    return false
  })
  return DecorationSet.create(doc, decorations)
}
