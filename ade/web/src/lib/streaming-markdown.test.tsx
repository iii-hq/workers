// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { Markdown, markdownTree, parseMarkdownBlocks } from './markdown'
import { createStreamingMarkdown } from './streaming-markdown'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const REPLIES: Record<string, string> = {
  prose: '# One\n\nSome **bold** text\nover two lines.\n\nTitle\n===\n\nEnd.',
  'a loose list that goes on':
    '- a\n\n- b\n\n  more b\n\n      code in b\n\n- c\n\nAfter.\n\n* other\n* list',
  'numbers as written': 'Steps:\n\n3. three\n6. six\n\nThen:\n\n7) seven\n',
  'code with blank lines':
    'Look:\n\n```ts\nconst a = 1\n\n\n# not a heading\n```\n\nDone.\n\n~~~\nopen\n\nstill',
  'indented code': 'Text.\n\n    one\n\n    two\n\nText.\n\n    three\n',
  table: 'Before.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n\nAfter.\n',
  'a rule that turns into a list item': '* a\n\n* * * x\n\nend\n',
  'a list indented differently below':
    'Text.\n\n  - a\n\n   - b\n\n    c\n\nend\n',
  'indented code without a blank line below': '    ```\n2) y\n',
  quotes: '> one\n\n> two\n> - x\n>\n> - y\n\nend\n',
  html: '<div>\n\ninside\n\n</div>\n\n<!-- a\n\nb -->\n\nend',
  'a link defined below':
    'See [docs] and [more][m].\n\nText.\n\n[docs]: https://a.example\n\nText.\n\n[m]: https://b.example\n\nend',
  footnotes: 'A claim[^1].\n\nMore.\n\n[^1]: The note.\n\nend[^1]',
  mentions: 'Use @fn(a::b).\n\nRead #file(src/a b.ts) and `x`.\n\nend',
  'windows line ends': 'One.\r\n\r\n- a\r\n- b\r\n\r\nTwo.\r\n\r\nThree.',
}

/** Ids are numbered by where an element stands in what is rendered, and the two
 *  are not rendered as one tree. */
const html = (nodes: ReactNode) =>
  renderToStaticMarkup(nodes).replace(/_R_\w*?_/g, '')

const keys = (nodes: unknown) =>
  (nodes as Array<{ key?: string } | string>).map((node) =>
    typeof node === 'string' ? node : node.key,
  )

describe('createStreamingMarkdown', () => {
  it.each(Object.entries(REPLIES))('shows %s as one parse does', (_, text) => {
    for (const step of [1, 7]) {
      const read = createStreamingMarkdown(parseMarkdownBlocks)
      for (let end = step; end < text.length + step; end += step) {
        const prefix = text.slice(0, end)
        const nodes = read(prefix)
        expect(html(nodes), prefix).toBe(html(markdownTree(prefix, false)))
        expect(keys(nodes), prefix).toEqual(
          keys(parseMarkdownBlocks(prefix).nodes),
        )
      }
    }
  })

  it('parses only the open end, and keeps the elements above it', () => {
    const parse = vi.fn(parseMarkdownBlocks)
    const read = createStreamingMarkdown(parse)
    const above = 'A finished paragraph.\n\n'.repeat(50)
    const before = read(`${above}The open end\n`)
    parse.mockClear()
    const after = read(`${above}The open end\ngrows`)
    expect(after[0]).toBe(before[0])
    expect(after[98]).toBe(before[98])
    const longest = Math.max(...parse.mock.calls.map(([text]) => text.length))
    expect(longest).toBeLessThan(60)
  })

  it.each([
    ['rewritten', '- a\n\n# h\n', '- a\n\n- b\n'],
    ['cut short', '* a\n\n* * *\n', '* a\n\n* '],
  ])('reads a finished block again when what follows is %s', (_, was, is) => {
    const read = createStreamingMarkdown(parseMarkdownBlocks)
    read(was)
    expect(renderToStaticMarkup(read(is))).toBe(
      renderToStaticMarkup(markdownTree(is, false)),
    )
  })

  it('goes on in pieces after what only looked like a definition', () => {
    const parse = vi.fn(parseMarkdownBlocks)
    const read = createStreamingMarkdown(parse)
    read('[Note]: this')
    const above = `[Note]: this is prose\n\n${'A paragraph.\n\n'.repeat(20)}`
    read(`${above}The end\n`)
    read(`${above}The end\ngrows`)
    parse.mockClear()
    read(`${above}The end\ngrows on`)
    const longest = Math.max(...parse.mock.calls.map(([text]) => text.length))
    expect(longest).toBeLessThan(60)
  })

  it('starts over when the text is replaced', () => {
    const read = createStreamingMarkdown(parseMarkdownBlocks)
    read('One.\n\nTwo.\n\nThree.\n')
    expect(renderToStaticMarkup(read('Other.'))).toBe(
      renderToStaticMarkup(markdownTree('Other.', false)),
    )
  })
})

describe('Markdown while streaming', () => {
  afterEach(() => document.body.replaceChildren())

  it('keeps every block in place when the reply finishes', () => {
    const container = document.body.appendChild(document.createElement('div'))
    const root = createRoot(container)
    const text = '# Title\n\nOne.\n\nTwo.\n\n- a\n- b'
    act(() => root.render(<Markdown streaming>{text.slice(0, 20)}</Markdown>))
    act(() => root.render(<Markdown streaming>{text}</Markdown>))
    const blocks = [...(container.firstElementChild?.children ?? [])]
    expect(blocks).toHaveLength(4)
    act(() => root.render(<Markdown>{text}</Markdown>))
    expect([...(container.firstElementChild?.children ?? [])]).toEqual(blocks)
    expect(
      blocks.every((b, i) => container.firstElementChild?.children[i] === b),
    ).toBe(true)
    act(() => root.unmount())
  })
})
