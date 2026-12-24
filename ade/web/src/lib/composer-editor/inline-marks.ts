// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

import { InputRule, markInputRule } from '@tiptap/core'
import {
  Bold,
  starInputRegex as boldStarInputRegex,
} from '@tiptap/extension-bold'
import { Code } from '@tiptap/extension-code'
import { Italic, starInputRegex } from '@tiptap/extension-italic'
import {
  Strike,
  inputRegex as strikeInputRegex,
} from '@tiptap/extension-strike'
import type {
  MarkType,
  Node as ProseMirrorNode,
  ResolvedPos,
} from '@tiptap/pm/model'
import {
  type EditorState,
  Plugin,
  PluginKey,
  TextSelection,
  type Transaction,
} from '@tiptap/pm/state'
import { ReplaceStep } from '@tiptap/pm/transform'
import { buildTiptapContent } from './from-markdown'
import { MARKDOWN_SOURCE_MARK } from './rich-text'
import { serializeEditorDoc } from './to-markdown'

type CodePair = { from: number; to: number }

const codePairKey = new PluginKey<CodePair[]>('typedBacktickPairs')

// Input rules only see text before the caret, so filling an already typed
// pair needs a separate exit handler. Only typed pairs opt into that handler.
function codePairCaretPlugin(type: MarkType) {
  return new Plugin<CodePair[]>({
    key: codePairKey,
    state: {
      init: () => [],
      apply(tr, pairs) {
        const mapped = pairs.flatMap((pair) => {
          const from = tr.mapping.mapResult(pair.from, 1)
          const to = tr.mapping.mapResult(pair.to, -1)
          return from.deleted || to.deleted
            ? []
            : [{ from: from.pos, to: to.pos }]
        })
        const typed =
          (tr.getMeta(codePairKey) as CodePair | undefined) ??
          composedCodePair(tr)
        return typed ? [...mapped, typed] : mapped
      },
    },
    props: {
      handleTextInput(view, from, to, text, insert) {
        if (view.composing || from !== to || text !== '`') return false
        const $from = view.state.doc.resolve(from)
        if (!$from.parent.isTextblock || $from.parent.type.spec.code)
          return false
        if (touchesMarkdownSource(view.state, from, to)) return false
        const before = $from.nodeBefore?.text ?? ''
        if (closesBacktickPair($from)) {
          view.dispatch(
            insert().setMeta(codePairKey, { from: from - 1, to: from + 1 }),
          )
          return true
        }
        if (before.endsWith('`')) return false

        // The opening tick can be typed after the closing one. Input rules
        // cannot recognize that pair because they only read before the caret.
        const after = $from.parent.textBetween(
          $from.parentOffset,
          $from.parent.content.size,
          '\n',
          '\n',
        )
        const match = /^([^`\n]+)`(?!`)/.exec(after)
        if (!match) return false
        const end = from + match[1]!.length
        let plain = true
        view.state.doc.nodesBetween(from, end + 1, (node) => {
          if (node.isInline && (!node.isText || node.marks.length > 0))
            plain = false
        })
        if (!plain) return false
        const tr = insert()
          .delete(end + 1, end + 2)
          .delete(from, from + 1)
        tr.addMark(from, end, type.create())
        tr.setSelection(TextSelection.create(tr.doc, from))
        tr.addStoredMark(type.create())
        view.dispatch(tr)
        return true
      },
    },
    appendTransaction(transactions, oldState, state) {
      if (
        !state.selection.empty ||
        oldState.selection.from === state.selection.from
      )
        return null
      if (transactions.some((tr) => tr.docChanged)) return null
      const pair = codePairKey
        .getState(state)
        ?.find(({ to }) => to === state.selection.from)
      if (!pair) return null
      const $start = state.doc.resolve(pair.from)
      const $end = state.selection.$from
      if (!$start.sameParent($end) || $start.parent.type.spec.code) return null
      if (
        $start.nodeBefore?.text?.endsWith('`') ||
        $end.nodeAfter?.text?.startsWith('`') ||
        !/^`[^`]+`$/.test(state.doc.textBetween(pair.from, pair.to))
      ) {
        return null
      }
      let plain = true
      state.doc.nodesBetween(pair.from, pair.to, (node) => {
        if (node.isInline && (!node.isText || node.marks.length > 0))
          plain = false
      })
      if (!plain) return null
      const tr = state.tr
        .delete(pair.to - 1, pair.to)
        .delete(pair.from, pair.from + 1)
      tr.addMark(pair.from, pair.to - 2, type.create())
      tr.setSelection(TextSelection.create(tr.doc, pair.to - 2))
      tr.removeStoredMark(type)
      return tr
    },
  })
}

/**
 * Whether a backtick typed at `$pos` would complete an empty `` pair. The
 * backtick before `$pos` only opens one when earlier backticks are all paired.
 */
function closesBacktickPair($pos: ResolvedPos): boolean {
  return (
    $pos.parent.isTextblock &&
    !$pos.parent.type.spec.code &&
    /(^|[^`])`$/.test($pos.nodeBefore?.text ?? '') &&
    literalBackticksBefore($pos) % 2 === 1
  )
}

/**
 * Layouts where backtick is a dead key type it through composition, and the
 * pair handler above skips composing input. Read the pair
 * from the composed insert instead; dispatching mid-composition would break it.
 */
function composedCodePair(tr: Transaction): CodePair | undefined {
  if (tr.getMeta('composition') === undefined || tr.steps.length !== 1) {
    return undefined
  }

  const step = tr.steps[0]
  if (
    !(step instanceof ReplaceStep) ||
    step.from !== step.to ||
    step.slice.size !== 1
  ) {
    return undefined
  }

  if (step.slice.content.firstChild?.text !== '`') {
    return undefined
  }

  if (!closesBacktickPair(tr.before.resolve(step.from))) {
    return undefined
  }

  return { from: step.from - 1, to: step.from + 1 }
}

/**
 * Tiptap's code mark excludes every other mark, which rejects the `bold+code`
 * spans markdown like `**\`x\`**` parses into and drops the whole insert.
 */
export const ComposerCodeExtension = Code.extend({
  excludes: 'code',
  // The forward arrow leaves code through the caret stops at styled edges, so
  // the stock exit (inserting a space at the end of a line) is not needed.
  exitable: false,
  // Code reads left to right inside an Arabic or Hebrew line, and the isolate
  // keeps its punctuation from trading places with the text around it.
  addOptions() {
    return { ...this.parent!(), HTMLAttributes: { dir: 'ltr' } }
  },
  addProseMirrorPlugins() {
    return [...(this.parent?.() ?? []), codePairCaretPlugin(this.type)]
  },
  // Tiptap's rule reads back from the caret, so after a literal `enabled` the
  // next typed backtick would reuse its closing backtick and wrap ` and ` in
  // code. Backticks pair left to right, so skip an opener that closes a pair.
  addInputRules() {
    return (this.parent?.() ?? []).map(
      (rule) =>
        new InputRule({
          find: rule.find,
          undoable: rule.undoable,
          handler: (props) => {
            if (
              literalBackticksBefore(
                props.state.doc.resolve(props.range.from),
              ) %
                2 ===
                1 ||
              touchesMarkdownSource(
                props.state,
                props.range.from,
                props.range.to,
              )
            ) {
              return null
            }

            return rule.handler(props)
          },
        }),
    )
  },
})

/** Counts backticks typed as plain text before `$pos` in its textblock; code text never pairs. */
function literalBackticksBefore($pos: ResolvedPos): number {
  let count = 0
  $pos.parent.forEach((node, offset) => {
    if (offset >= $pos.parentOffset) return
    if (!node.isText) {
      count = 0
      return
    }
    if (node.marks.some((mark) => mark.type.spec.code)) return

    const text = node.text!.slice(0, $pos.parentOffset - offset)
    count += [...text.matchAll(/(?<!`)`(?!`)/g)].length
  })
  return count
}

/**
 * Whether `from`-`to`, or the caret at `from`, is in shown Markdown source.
 * Typed delimiters there stay text until the caret leaves and the source is parsed.
 */
function touchesMarkdownSource(
  state: EditorState,
  from: number,
  to: number,
): boolean {
  const type = state.schema.marks[MARKDOWN_SOURCE_MARK]
  if (!type) return false
  if (from < to) return state.doc.rangeHasMark(from, to, type)
  const $pos = state.doc.resolve(from)
  return [$pos.nodeBefore, $pos.nodeAfter].some(
    (node) => node && type.isInSet(node.marks),
  )
}

// Code permits nested emphasis, so Tiptap's exclusion check cannot protect literal delimiters.
function markInputRuleOutsideCode(find: RegExp, type: MarkType) {
  const rule = markInputRule({ find, type })
  return new InputRule({
    find,
    handler: (props) => {
      const { state, range, match } = props
      const code = state.schema.marks.code
      const content = match[match.length - 1] ?? ''
      const textStart = range.from + match[0].indexOf(content)
      const textEnd = textStart + content.length
      if (touchesMarkdownSource(state, range.from, range.to)) return null
      // CommonMark, and pasted text, leave delimiters that touch whitespace inside literal.
      if (/^\s|\s$/.test(content)) return null
      if (
        code &&
        (state.doc.rangeHasMark(
          range.from + match[0].search(/\S/),
          textStart,
          code,
        ) ||
          state.doc.rangeHasMark(textEnd, state.selection.from, code))
      ) {
        return null
      }
      return rule.handler(props)
    },
  })
}

const SURROUND_MARKS: Record<string, string> = {
  '`': 'code',
  '*': 'italic',
  _: 'italic',
}

export function surroundSelectionWithMark(
  state: EditorState,
  from: number,
  to: number,
  marker: string,
) {
  const markType = state.schema.marks[SURROUND_MARKS[marker] ?? '']
  if (!markType || touchesMarkdownSource(state, from, to)) return null
  const $from = state.doc.resolve(from)
  if (
    !$from.sameParent(state.doc.resolve(to)) ||
    !$from.parent.type.allowsMarkType(markType)
  ) {
    return null
  }
  // Inline markdown cannot span lines, so keep literal wrapping across hard breaks.
  let crossesLine = false
  state.doc.nodesBetween(from, to, (node) => {
    if (node.type.name === 'hardBreak') crossesLine = true
    return !crossesLine
  })
  if (crossesLine) return null
  const tr = state.tr.addMark(from, to, markType.create())
  // Nearby delimiters can change how the saved span parses. Atoms are opaque
  // to inline markdown, so use a placeholder instead of parsing their sources.
  const children: ProseMirrorNode[] = []
  tr.doc.resolve(from).parent.forEach((node) => {
    children.push(
      node.isAtom && !node.isText && node.type.name !== 'hardBreak'
        ? state.schema.text('\uFFFC', node.marks)
        : node,
    )
  })
  const paragraph = state.schema.nodes.paragraph!.create(null, children)
  const markdown = serializeEditorDoc(
    state.doc.type.create(null, paragraph),
  ).value
  const rebuilt = buildTiptapContent(markdown, { blocks: false })
  const restored = state.schema.nodeFromJSON({ type: 'doc', content: rebuilt })
  return paragraph.content.eq(restored.firstChild!.content) ? tr : null
}

/**
 * The composer writes italic and bold as `*text*` and `**text**`, so it keeps
 * only the `*` shortcuts. Tiptap's `_` rules fire on identifiers like
 * `node_modules` or `__init__` and format back to an earlier underscore.
 */
export const ComposerItalicExtension = Italic.extend({
  addInputRules() {
    return [markInputRuleOutsideCode(starInputRegex, this.type)]
  },
})

export const ComposerBoldExtension = Bold.extend({
  addInputRules() {
    return [markInputRuleOutsideCode(boldStarInputRegex, this.type)]
  },
})

export const ComposerStrikeExtension = Strike.extend({
  addInputRules() {
    return [markInputRuleOutsideCode(strikeInputRegex, this.type)]
  },
})

/**
 * Tiptap's block chords can nest blocks inside quotes that the serializer cannot write,
 * silently dropping their text from stored drafts.
 */
export function withoutBlockChords<Shortcuts extends Record<string, unknown>>(
  shortcuts: Shortcuts | undefined,
  drop: readonly string[],
): Shortcuts {
  return Object.fromEntries(
    Object.entries(shortcuts ?? {}).filter(([key]) => !drop.includes(key)),
  ) as Shortcuts
}
