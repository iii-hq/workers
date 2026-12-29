import { mathFromMarkdown } from 'mdast-util-math'
import { math } from 'micromark-extension-llm-math'
import { MAX_LENGTH } from './typeset'
import { withOpenDisplayMath, withWholeDisplayMath } from './whole-display-math'

interface Node {
  type: string
  lang?: string | null
  value?: string
  data?: unknown
  children?: Node[]
  position?: {
    start: { offset?: number; line: number }
    end: { offset?: number; line: number }
  }
}

interface Processor {
  data(): Record<string, unknown[] | undefined>
  /** Set by remark-parse, which every other plugin comes after. */
  parser?: (document: string, file: unknown) => Node
}

/** What holds no formula: its letters, and none of its marks, are the text. */
const CODE = new Set(['code', 'inlineCode', 'html', 'thematicBreak'])

/** `source` at the same length, with its code as spaces. */
function withoutCode(source: string, tree: Node): string {
  let blanked = ''
  let copied = 0
  const visit = (node: Node) => {
    const start = node.position?.start.offset
    const end = node.position?.end.offset
    if (CODE.has(node.type) && start !== undefined && end !== undefined) {
      blanked += source.slice(copied, start) + ' '.repeat(end - start)
      copied = end
    } else node.children?.forEach(visit)
  }
  visit(tree)
  return blanked + source.slice(copied)
}

/**
 * Reads `$…$`, `$$…$$`, `\(…\)`, `\[…\]` and a closed `math` block as
 * formulas. What is a price, a variable or code is decided by the tokenizer,
 * with T3 Code's changes (`patches/`, see `ade/NOTICE`).
 *
 * `writing`: the text is still growing at its end.
 *
 * Each becomes a `code` element with the class `math-inline` or
 * `math-display`, which `markdown.tsx` draws, and carries what was written.
 */
export function remarkMath(this: unknown, { writing = false } = {}) {
  const processor = this as Processor
  const { parser } = processor
  if (parser) {
    // The file keeps the text as it was written, which is what is copied.
    processor.parser = (document, file) => {
      const blank = (text: string) => withoutCode(text, parser(text, file))
      const whole = withWholeDisplayMath(document, blank)
      return parser(writing ? withOpenDisplayMath(whole, blank) : whole, file)
    }
  }
  const data = processor.data()
  data.micromarkExtensions = [
    ...(data.micromarkExtensions ?? []),
    math({ singleDollarTextMath: true }),
  ]
  data.fromMarkdownExtensions = [
    ...(data.fromMarkdownExtensions ?? []),
    mathFromMarkdown(),
  ]
  return (tree: Node, file: { value?: unknown }) => {
    const source = typeof file.value === 'string' ? file.value : ''
    const visit = (node: Node) => {
      const start = node.position?.start.offset
      const end = node.position?.end.offset
      if (start !== undefined && end !== undefined) {
        const written = source.slice(start, end)
        if (node.type === 'inlineMath') {
          node.data = {
            hName: 'code',
            ...formula(node, written, /^(?:\$\$|\\\[)/.test(written)),
          }
        } else if (node.type === 'math' || isClosedMathBlock(node, written)) {
          node.type = 'math'
          const { hProperties, hChildren } = formula(node, written, true)
          node.data = {
            hName: 'pre',
            hChildren: [
              {
                type: 'element',
                tagName: 'code',
                properties: hProperties,
                children: hChildren,
              },
            ],
          }
        }
      }
      node.children?.forEach(visit)
    }
    visit(tree)
  }
}

function formula(node: Node, written: string, display: boolean) {
  return {
    hProperties: {
      className: ['language-math', display ? 'math-display' : 'math-inline'],
      dataMathSource: written,
    },
    hChildren: [{ type: 'text', value: node.value ?? '' }],
  }
}

/** While it is being written, a `math` block is the code block it looks like. */
function isClosedMathBlock(node: Node, written: string): boolean {
  if (node.type !== 'code' || node.lang !== 'math' || !node.position) {
    return false
  }
  const open = /^[ \t]*(`{3,}|~{3,})/.exec(written)?.[1]
  const close = /[\r\n][ \t>]*(`{3,}|~{3,})[ \t\r]*$/.exec(written)?.[1]
  if (!open || !close) return false
  if (open[0] !== close[0] || close.length < open.length) return false
  // A closer that is indented too far is still part of the block's text.
  const lines = node.value ? node.value.split(/\r\n|\r|\n/).length : 0
  return node.position.end.line - node.position.start.line + 1 >= lines + 2
}

/** A line that can start a formula of several lines, blank ones included. */
const OPENER = /^ {0,3}(?:(\$\$)|\\\[[ \t]*$)/gm
const BRACKET_CLOSER = /^[ \t]*\\\][ \t]*$/m

/**
 * Where a formula starts whose end may still come. Until then it reads as
 * paragraphs, and none of them is finished: the closing line would make one
 * formula of them all. One that is too long to be drawn holds nothing back.
 * Infinity when there is none.
 */
export function openMathAt(source: string, blocks: Node[]): number {
  for (const { type, position } of blocks) {
    if (type !== 'paragraph' && type !== 'heading') continue
    const start = position?.start.offset
    if (start === undefined) continue
    const text = source.slice(start, position?.end.offset)
    for (const opener of text.matchAll(OPENER)) {
      const at = start + opener.index
      const rest = source.slice(at + opener[0].length)
      const closed = opener[1] ? rest.includes('$$') : BRACKET_CLOSER.test(rest)
      if (!closed && rest.length <= MAX_LENGTH) return at
    }
  }
  return Number.POSITIVE_INFINITY
}
