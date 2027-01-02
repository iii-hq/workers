// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it } from 'vitest'
import { countIn, domRuns, findNeedle, findRanges, folded } from './find-text'
import { Markdown, markdownRuns } from './markdown'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let unmount: (() => void) | undefined
afterEach(() => unmount?.())

async function drawn(text: string): Promise<Element> {
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  unmount = () => {
    act(() => root.unmount())
    host.remove()
  }
  await act(async () => root.render(<Markdown>{text}</Markdown>))
  return host.querySelector('[data-markdown]') as Element
}

const REPLIES: Record<string, string> = {
  prose: '# One\n\nSome **bold** text\nover  two lines.\n\nEnd\\\nof it.',
  lists: '- a\n- b **c**\n\n  more b\n\n1. one\n   - under it\n2. two',
  code: 'Look at `const a`:\n\n```ts\nconst a = 1\n\n  return a\n```\n\n    indented\n    twice\n',
  'a shell block': '```sh\n$ pnpm test\nok\n```',
  table: '| a | b |\n|---|---:|\n| 1 `x` | 2 |\n| [l](https://a.example) | 4 |',
  'a task list': '- [ ] open\n- [x] ~~done~~ over',
  'a file link': 'See [the shelf](/tmp/shelf.ts:12) and `src/a.ts`.',
  quotes: '> one\n> two\n>\n> - x\n\nend',
  links:
    'Two [PR](https://a.example/1)s, see [the **docs**][d].\n\n[d]: https://b.example',
  footnotes: 'A claim[^1].\n\n[^1]: The note.',
  mentions: 'Use @fn(a::b) and #file(src/a.ts) now, or @session(id="s1").',
  entities: 'a &lt; b &amp;&amp; c, caf&eacute;',
  html: 'A Vec<String> of <b>boxes</b>.\n\n<div>\n\ninside\n\n</div>\n\nend',
  pictures:
    'One ![a box](/tmp/box.png) two ![far](https://a.example/far.png) three, [![in a link](https://a.example/in.png)](https://a.example) four.',
  diagrams: 'Before\n\n```Mermaid\ngraph TD; A-->B\n```\n\nafter',
}

describe('find-text', () => {
  it.each(Object.entries(REPLIES))(
    'reads %s the same parsed and drawn',
    async (_, text) => {
      const root = await drawn(text)
      const runs = markdownRuns(text)
      expect(runs.length).toBeGreaterThan(0)
      expect(domRuns(root).map((run) => run.text)).toEqual(runs)
    },
  )

  it('finds a phrase across bold words and links, not across blocks', () => {
    const count = (text: string, query: string) =>
      countIn(markdownRuns(text).map(folded), findNeedle(query))
    expect(count('The **fold** is\nopen', 'FOLD is  open')).toBe(1)
    expect(count('two [PR](https://a.example)s', 'prs')).toBe(1)
    expect(count('one\n\ntwo', 'one two')).toBe(0)
    expect(count('```\none\ntwo\n```', 'one two')).toBe(0)
    expect(count('[PR](https://a.example)', 'example')).toBe(0)
    expect(count('aaaa', 'aa')).toBe(2)
    expect(count('words', '  ')).toBe(0)
    expect(count('```\nconst a   = 1\n```', 'a   = 1')).toBe(1)
    expect(count('a Vec<String>', 'string')).toBe(1)
    expect(count('ΟΔΟΣΗΜΑ', 'ΟΔΟΣ')).toBe(1)
  })

  it('marks what it finds, also through several nodes', async () => {
    const root = await drawn(
      'A **bo**x, a box\nand   a [bo*x*](https://a.example).',
    )
    const ranges = findRanges(root, findNeedle('box'))
    expect(ranges.map(String)).toEqual(['box', 'box', 'box'])
    const across = findRanges(root, findNeedle('box and a'))
    expect(across.map(String)).toEqual(['box\nand   a'])
  })

  it('keeps its places where a letter grows in lower case', async () => {
    const root = await drawn('İstanbul, box')
    expect(findRanges(root, findNeedle('BOX')).map(String)).toEqual(['box'])
  })
})
