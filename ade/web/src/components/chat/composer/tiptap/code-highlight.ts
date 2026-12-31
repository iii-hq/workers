import { Extension } from '@tiptap/core'
import type { Node as ProseMirrorNode } from '@tiptap/pm/model'
import { Plugin, PluginKey } from '@tiptap/pm/state'
import { Decoration, DecorationSet } from '@tiptap/pm/view'
import { Prism } from 'prism-react-renderer'
import { syntaxTheme } from '@/lib/syntax'

interface ColoredRange {
  from: number
  to: number
  style: string
}

/** Colouring more than this at every key would be felt. */
const MAX_COLORED_LENGTH = 20_000

const STYLE_OF = new Map(
  syntaxTheme.styles.flatMap(({ types, style }) =>
    types.map((type) => [
      type,
      [
        `color:${style.color}`,
        ...(style.fontStyle ? [`font-style:${style.fontStyle}`] : []),
      ].join(';'),
    ]),
  ),
)

type PrismTokens = ReturnType<typeof Prism.tokenize>

function collect(
  tokens: PrismTokens,
  start: number,
  outer: string | undefined,
  out: ColoredRange[],
): number {
  let at = start
  for (const token of tokens) {
    if (typeof token === 'string') {
      if (outer && token.trim()) {
        out.push({ from: at, to: at + token.length, style: outer })
      }
      at += token.length
      continue
    }
    const style = [token.type, token.alias ?? []]
      .flat()
      .reduce<string | undefined>((s, t) => STYLE_OF.get(t) ?? s, outer)
    const inner = Array.isArray(token.content) ? token.content : [token.content]
    at = collect(inner as PrismTokens, at, style, out)
  }
  return at
}

// Nodes never change, so typing colours only the block it changed.
const coloredBlocks = new WeakMap<ProseMirrorNode, ColoredRange[]>()

/** The colours of a code block's text, as in the sent message. */
export function coloredRanges(block: ProseMirrorNode): ColoredRange[] {
  const known = coloredBlocks.get(block)
  if (known) return known
  const code = block.textContent
  const language = String(block.attrs.language ?? '')
    .trim()
    .toLowerCase()
  const grammar = Object.hasOwn(Prism.languages, language)
    ? Prism.languages[language]
    : undefined
  const ranges: ColoredRange[] = []
  if (grammar && code.length <= MAX_COLORED_LENGTH) {
    collect(Prism.tokenize(code, grammar), 0, undefined, ranges)
  }
  coloredBlocks.set(block, ranges)
  return ranges
}

function decorate(doc: ProseMirrorNode): DecorationSet {
  const decorations: Decoration[] = []
  doc.forEach((block, pos) => {
    if (block.type.name !== 'codeBlock') return
    const language = String(block.attrs.language ?? '').trim()
    if (language) {
      decorations.push(
        Decoration.node(pos, pos + block.nodeSize, {
          'data-language': language,
        }),
      )
    }
    for (const { from, to, style } of coloredRanges(block)) {
      decorations.push(
        Decoration.inline(pos + 1 + from, pos + 1 + to, { style }),
      )
    }
  })
  return DecorationSet.create(doc, decorations)
}

const key = new PluginKey<DecorationSet>('composer-code-highlight')

export const ComposerCodeHighlight = Extension.create({
  name: 'composer-code-highlight',
  addProseMirrorPlugins: () => [
    new Plugin<DecorationSet>({
      key,
      state: {
        init: (_config, { doc }) => decorate(doc),
        apply: (tr, shown) => (tr.docChanged ? decorate(tr.doc) : shown),
      },
      props: { decorations: (state) => key.getState(state) },
    }),
  ],
})
