// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { InputRule, wrappingInputRule } from '@tiptap/core'
import type { NodeType, ResolvedPos } from '@tiptap/pm/model'
import { isInDiffHunk } from '@/lib/composer-editor/diff-hunk'
import { convertBulletItemToTask } from '@/lib/composer-editor/list-commands'

/** Wait for a character after '- ' so task markers reach their input rule before becoming bullets. */
export function listMarkerInputRule(
  find: RegExp,
  listType: 'bulletList' | 'orderedList',
): InputRule {
  return new InputRule({
    find,
    handler: ({ state, range, match, chain }) => {
      const marker = match.groups?.marker ?? '-'
      const space = match.groups?.space ?? ' '
      const carried = match.groups?.carried ?? ''
      // Nested lists would serialize flat, so accept only top-level paragraphs.
      const $from = state.doc.resolve(range.from)
      if ($from.parent.type.name !== 'paragraph' || $from.depth !== 1)
        return null
      if (isInDiffHunk(state.doc, $from.before())) return null
      const command = chain()
        .deleteRange(range)
        .wrapInList(
          listType,
          listType === 'orderedList'
            ? { start: Number.parseInt(marker, 10) || 1 }
            : {},
        )
        .updateAttributes('listItem', { marker, space })
      ;(carried ? command.insertContent(carried) : command).run()
      return undefined
    },
  })
}

export const bulletToTaskInputRule = new InputRule({
  find: /^\[([ xX])\] $/,
  handler: ({ state, range, match, chain }) => {
    const $from = state.doc.resolve(range.from)
    const item = $from.node(-1)
    if (
      $from.parent.type.name !== 'paragraph' ||
      item?.type.name !== 'listItem'
    )
      return null
    if (
      !['-', '*', '+'].includes(
        (item.attrs as { marker?: string }).marker ?? '',
      )
    )
      return null
    chain()
      .command(({ tr }) => {
        convertBulletItemToTask(tr, range.from, range.to, match[1] ?? ' ')
        return true
      })
      .run()
    return undefined
  },
})

export function taskInputRule(type: NodeType): InputRule {
  const rule = wrappingInputRule({
    find: /^- \[([ xX])\] $/,
    type,
    getAttributes: ([, mark]) => ({
      checked: mark !== ' ',
      tick: mark === 'X' ? 'X' : 'x',
    }),
  })
  return new InputRule({
    find: rule.find,
    handler: (props) => {
      const { doc } = props.state
      const $from = doc.resolve(props.range.from)
      return $from.depth === 1 && !isInDiffHunk(doc, $from.before())
        ? rule.handler(props)
        : null
    },
  })
}

export function hasAncestor($pos: ResolvedPos, name: string): boolean {
  for (let depth = $pos.depth; depth > 0; depth -= 1) {
    if ($pos.node(depth).type.name === name) return true
  }
  return false
}

export const blockquoteInputRule = new InputRule({
  find: /^>(\s)$/,
  handler: ({ state, range, match, chain }) => {
    const $from = state.doc.resolve(range.from)
    if ($from.parent.type.name !== 'paragraph' || $from.depth !== 1) return null
    chain()
      .deleteRange(range)
      .wrapIn('blockquote', { prefix: `>${match[1] ?? ' '}` })
      .run()
    return undefined
  },
})

/** Require a space after *** or ___ to preserve bold typing. Lists and quotes cannot serialize rules. */
export const horizontalRuleInputRule = new InputRule({
  find: /^(---|\*\*\*|___)\s?$/,
  handler: ({ state, range, match, chain }) => {
    const source = match[0] ?? '---'
    if (!source.startsWith('---') && !/\s$/.test(source)) return null
    const $from = state.doc.resolve(range.from)
    if ($from.parent.type.name !== 'paragraph' || $from.depth !== 1) return null
    chain()
      .deleteRange(range)
      .setHorizontalRule()
      .command(({ tr }) => {
        const $pos = tr.selection.$from
        const index = $pos.index(0) - 1
        if (index < 0) return true
        const rulePos = $pos.posAtIndex(index, 0)
        const rule = tr.doc.nodeAt(rulePos)
        if (rule?.type.name === 'horizontalRule') {
          tr.setNodeMarkup(rulePos, undefined, { ...rule.attrs, source })
        }
        return true
      })
      .run()
    return undefined
  },
})

/** Require a space to preserve PR references; lists and quotes cannot serialize headings. */
export const headingInputRule = new InputRule({
  find: /^(#{1,6})(\s)$/,
  handler: ({ state, range, match, chain }) => {
    const $from = state.doc.resolve(range.from)
    if ($from.parent.type.name !== 'paragraph' || $from.depth !== 1) return null
    chain()
      .deleteRange(range)
      .setNode('heading', {
        level: match[1]?.length ?? 1,
        space: match[2] ?? ' ',
      })
      .run()
    return undefined
  },
})
