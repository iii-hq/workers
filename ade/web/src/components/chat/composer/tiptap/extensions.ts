// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { Extension, type Extensions, getSchema } from '@tiptap/core'
import { Paragraph } from '@tiptap/extension-paragraph'
import StarterKit from '@tiptap/starter-kit'
import {
  ComposerBlockExtensions,
  ComposerCodeBlockExtension,
  ComposerListExtensions,
  ComposerTaskItemExtension,
  ComposerTaskListExtension,
} from '@/lib/composer-editor/block-extensions'
import {
  ComposerBoldExtension,
  ComposerCodeExtension,
  ComposerItalicExtension,
  ComposerStrikeExtension,
} from '@/lib/composer-editor/inline-marks'
import { ComposerTextDirectionExtension } from '@/lib/composer-editor/line-direction'
import { ComposerMarkdownSourceExtension } from '@/lib/composer-editor/markdown-source'
import {
  COMPOSER_UNDO_GROUP_DELAY,
  type ComposerChangeKind,
  groupUndoByChangeKind,
} from '@/lib/composer-editor/undo-grouping'
import { ComposerChipSelectionExtension } from './chip-selection'
import { ComposerCodeHighlight } from './code-highlight'
import { ComposerImeSelectAll } from './ime-select-all'
import {
  blockquoteInputRule,
  bulletToTaskInputRule,
  headingInputRule,
  horizontalRuleInputRule,
  listMarkerInputRule,
  taskInputRule,
} from './input-rules'
import { ComposerAttachmentNode, ComposerTokenNode } from './nodes'
import { ComposerPlacesExtension } from './place'
import { ComposerSkillPhrases } from './skill-phrases'

/** Decides the undo group before the history plugin applies the transaction. */
const ComposerUndoGroupingExtension = Extension.create<
  Record<string, never>,
  { previous: ComposerChangeKind | null }
>({
  name: 'composer-undo-grouping',
  addStorage() {
    return { previous: null }
  },
  dispatchTransaction({ transaction, next }) {
    this.storage.previous = groupUndoByChangeKind(
      transaction,
      this.storage.previous,
    )
    next(transaction)
  },
})

const BLOCK_INPUT_RULES = {
  blockquote: blockquoteInputRule,
  horizontalRule: horizontalRuleInputRule,
  heading: headingInputRule,
}

/** One list for every composer: Tiptap compares extensions by identity. */
export const COMPOSER_EXTENSIONS: Extensions = [
  StarterKit.configure({
    blockquote: false,
    bold: false,
    bulletList: false,
    code: false,
    codeBlock: false,
    dropcursor: false,
    gapcursor: false,
    heading: false,
    horizontalRule: false,
    italic: false,
    link: false,
    listItem: false,
    listKeymap: false,
    orderedList: false,
    paragraph: false,
    strike: false,
    trailingNode: false,
    underline: false,
    undoRedo: { newGroupDelay: COMPOSER_UNDO_GROUP_DELAY },
  }),
  // Ctrl/Cmd+click would otherwise select and outline the whole line.
  Paragraph.extend({ selectable: false }),
  ComposerUndoGroupingExtension,
  ComposerPlacesExtension,
  ComposerTextDirectionExtension,
  ComposerTokenNode,
  ComposerAttachmentNode,
  ComposerChipSelectionExtension,
  ComposerImeSelectAll,
  ComposerMarkdownSourceExtension,
  ComposerItalicExtension,
  ComposerBoldExtension,
  ComposerStrikeExtension,
  ComposerCodeExtension,
  ComposerCodeBlockExtension,
  ComposerCodeHighlight,
  ComposerSkillPhrases,
  ...ComposerBlockExtensions.map((extension) => {
    const rule =
      BLOCK_INPUT_RULES[extension.name as keyof typeof BLOCK_INPUT_RULES]
    return rule ? extension.extend({ addInputRules: () => [rule] }) : extension
  }),
  ...ComposerListExtensions.map((extension) =>
    extension.name === 'listItem'
      ? extension
      : extension.extend({
          addInputRules: () =>
            extension.name === 'bulletList'
              ? [
                  listMarkerInputRule(
                    /^(?<marker>[*+])(?<space>\s)$/,
                    'bulletList',
                  ),
                  listMarkerInputRule(
                    /^(?<marker>-)(?<space>[ \t]+)(?<carried>[^\s[])$/,
                    'bulletList',
                  ),
                ]
              : [
                  listMarkerInputRule(
                    /^(?<marker>\d{1,9}[.)])(?<space>\s)$/,
                    'orderedList',
                  ),
                ],
        }),
  ),
  ComposerTaskListExtension,
  ComposerTaskItemExtension.extend({
    addInputRules() {
      return [taskInputRule(this.type), bulletToTaskInputRule]
    },
  }),
]

/** The same nodes and marks, for reading a draft before an editor exists. */
export const COMPOSER_SCHEMA = getSchema(COMPOSER_EXTENSIONS)
