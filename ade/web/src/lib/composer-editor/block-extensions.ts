// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

import { type Editor, mergeAttributes } from '@tiptap/core'
import { Blockquote } from '@tiptap/extension-blockquote'
import { CodeBlock } from '@tiptap/extension-code-block'
import { Heading } from '@tiptap/extension-heading'
import { HorizontalRule } from '@tiptap/extension-horizontal-rule'
import { BulletList, ListItem, OrderedList } from '@tiptap/extension-list'
import { TaskItem } from '@tiptap/extension-task-item'
import { TaskList } from '@tiptap/extension-task-list'
import {
  joinBackward,
  joinForward,
  joinTextblockBackward,
} from '@tiptap/pm/commands'
import { Plugin, TextSelection } from '@tiptap/pm/state'
import { withoutBlockChords } from './inline-marks'
import {
  backspaceAcrossList,
  deleteAcrossList,
  listItemTypeAt,
  startsBelowList,
} from './list-commands'
import { listNormalizationPlugin } from './list-normalization'

// Markdown supports one paragraph followed by nested lists per item.
const LIST_ITEM_CONTENT = 'paragraph list*'

/** Task lists come from `- [ ]` alone; Mod-Shift-9 would nest one in a quote. */
export const ComposerTaskListExtension = TaskList.extend({
  addKeyboardShortcuts() {
    return withoutBlockChords(this.parent?.(), ['Mod-Shift-9'])
  },
})

/** Tiptap's nesting shortcuts leave indent unchanged, so rebuilding the draft undoes them. */
const LIST_NESTING_KEYS = ['Tab', 'Shift-Tab']

export const ComposerTaskItemExtension = TaskItem.extend({
  content: LIST_ITEM_CONTENT,
  addAttributes() {
    return {
      ...this.parent?.(),
      indent: { default: '' },
      tick: { default: 'x' },
      markerSpace: { default: ' ' },
      contentSpace: { default: null },
    }
  },
  addKeyboardShortcuts() {
    return withoutBlockChords(this.parent?.(), LIST_NESTING_KEYS)
  },
}).configure({ nested: true })

export const ComposerCodeBlockExtension = CodeBlock.extend({
  // Tiptap's own would take `~~~`, and make blocks in lists and quotes, which
  // cannot be written as Markdown. Enter opens one (`convertCodeFenceOnEnter`).
  addInputRules: () => [],
  addAttributes() {
    return {
      ...this.parent?.(),
      language: { default: '' },
      fence: { default: '```' },
      close: { default: '\n```' },
    }
  },
  addKeyboardShortcuts() {
    return {
      ...withoutBlockChords(this.parent?.(), ['Mod-Alt-c']),
      Backspace: () => unwrapCodeBlockAtStart(this.editor),
    }
  },
})

// Joining with the previous line would lose the fence and leave stray code lines.
function unwrapCodeBlockAtStart(editor: Editor): boolean {
  const { $from, empty } = editor.state.selection
  if (
    !empty ||
    $from.parent.type.name !== 'codeBlock' ||
    $from.parentOffset !== 0
  )
    return false
  const { schema } = editor.state
  const paragraphs = $from.parent.textContent
    .split('\n')
    .map((line) =>
      schema.nodes.paragraph!.create(null, line ? schema.text(line) : null),
    )
  const start = $from.before()
  const tr = editor.state.tr.replaceWith(start, $from.after(), paragraphs)
  editor.view.dispatch(tr.setSelection(TextSelection.create(tr.doc, start + 1)))
  return true
}

const ComposerListItemExtension = ListItem.extend({
  content: LIST_ITEM_CONTENT,
  addAttributes() {
    return {
      ...this.parent?.(),
      indent: { default: '' },
      marker: { default: '-' },
      space: { default: ' ' },
    }
  },
  addCommands() {
    return {
      ...this.parent?.(),
      // Tiptap's Cmd/Option/Shift+Backspace join backward, which would nest an item under the one above.
      joinBackward:
        () =>
        ({ state, dispatch }) =>
          ((listItemTypeAt(state.selection.$from) !== null ||
            startsBelowList(state.selection.$from)) &&
            joinTextblockBackward(state, dispatch)) ||
          joinBackward(state, dispatch),
      // Cmd/Option+Delete join forward, which would nest the next item under this one.
      joinForward:
        () =>
        ({ state, dispatch }) =>
          (listItemTypeAt(state.selection.$from) !== null &&
            deleteAcrossList(state, dispatch)) ||
          joinForward(state, dispatch),
    }
  },
  addKeyboardShortcuts() {
    return {
      ...withoutBlockChords(this.parent?.(), LIST_NESTING_KEYS),
      // Replacing Tiptap's Backspace drops its undoInputRule, which keeps a just-typed "+ " literal.
      Backspace: () =>
        this.editor.commands.undoInputRule() ||
        backspaceAcrossList(this.editor),
      Delete: () =>
        deleteAcrossList(this.editor.state, this.editor.view.dispatch),
    }
  },
  // ProseMirror can reuse the parent list when only an item's marker changes.
  // Item metadata lets CSS resize its gutter through CommonMark's nine-digit limit.
  renderHTML({ node, HTMLAttributes }) {
    const marker = String(node.attrs.marker)
    return [
      'li',
      mergeAttributes(HTMLAttributes, {
        'data-marker': marker,
        'data-marker-width': Math.min(marker.length, 10),
      }),
      0,
    ]
  },
})

export const ComposerListExtensions = [
  BulletList.extend({
    addProseMirrorPlugins() {
      return [
        ...(this.parent?.() ?? []),
        listNormalizationPlugin(() => this.editor.view.composing),
      ]
    },
    addKeyboardShortcuts() {
      return withoutBlockChords(this.parent?.(), ['Mod-Shift-8'])
    },
  }),
  OrderedList.extend({
    addKeyboardShortcuts() {
      return withoutBlockChords(this.parent?.(), ['Mod-Shift-7'])
    },
  }),
  ComposerListItemExtension,
]

const ComposerBlockquoteExtension = Blockquote.extend({
  content: 'paragraph+',
  addAttributes() {
    return { ...this.parent?.(), prefix: { default: '> ' } }
  },
  addKeyboardShortcuts() {
    return withoutBlockChords(this.parent?.(), ['Mod-Shift-b'])
  },
})

const ComposerHorizontalRuleExtension = HorizontalRule.extend({
  addAttributes() {
    return { ...this.parent?.(), source: { default: '---' } }
  },
  addProseMirrorPlugins() {
    return [
      ...(this.parent?.() ?? []),
      new Plugin({
        appendTransaction: (transactions, _, state) => {
          if (!transactions.some((tr) => tr.docChanged)) return null
          if (state.doc.lastChild?.type.name !== 'horizontalRule') return null
          return state.tr.insert(
            state.doc.content.size,
            state.schema.nodes.paragraph!.create(),
          )
        },
      }),
    ]
  },
})

const ComposerHeadingExtension = Heading.extend({
  addAttributes() {
    return { ...this.parent?.(), space: { default: ' ' } }
  },
  addKeyboardShortcuts() {
    return {}
  },
})

export const ComposerBlockExtensions = [
  ComposerBlockquoteExtension,
  ComposerHorizontalRuleExtension,
  ComposerHeadingExtension,
]
