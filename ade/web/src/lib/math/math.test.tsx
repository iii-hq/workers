// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import { SpawnPreview } from '@/components/chat/harness/SpawnView'
import { Message } from '@/components/chat/Message'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { MarkdownPreview } from '@/components/ui/MarkdownPreview'
import { DEFAULT_APPEARANCE, writeAppearance } from '@/lib/appearance-prefs'
import { Markdown, markdownTree, parseMarkdownBlocks } from '@/lib/markdown'
import { createStreamingMarkdown } from '@/lib/streaming-markdown'
import type { MathChunk } from './load'
import { RepliesAsWrittenContext } from './load'
import { mayContainMath } from './may-contain-math'
import { selectedText } from './selection'
import { escapeLiteralPercents, typeset } from './typeset'

/* The rules for the dollar signs and the percent signs are T3 Code's tests
   (MIT, Copyright (c) 2026 T3 Tools Inc., see `ade/NOTICE`). */
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const loads = vi.hoisted(() => ({ count: 0 }))
vi.mock('./chunk', async (original) => {
  loads.count++
  return await original()
})

let root: Root | undefined

function show(node: ReactNode) {
  const host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  act(() => root?.render(<TooltipProvider>{node}</TooltipProvider>))
  return host
}

const mount = (text: string) => show(<Markdown formulas>{text}</Markdown>)

afterEach(() => {
  act(() => {
    root?.unmount()
    writeAppearance(DEFAULT_APPEARANCE)
  })
  root = undefined
  document.body.replaceChildren()
  localStorage.clear()
})

// First in the file: nothing has asked for the chunk yet.
describe('a device with formulas off', () => {
  it('shows the text and loads nothing', async () => {
    const host = mount('Inline $x^2$ and \\(y\\).\n\n```math\nz\n```')
    await act(async () => {})
    expect(host.querySelector('[data-math]')).toBeNull()
    expect(host.textContent).toContain('Inline $x^2$ and (y).')
    expect(loads.count).toBe(0)
  })

  it('loads nothing for a text without a formula when they are on', async () => {
    writeAppearance({ math: true })
    mount('It costs $5 and $10. Set $HOME first.')
    await act(async () => {})
    expect(loads.count).toBe(0)
  })
})

describe('with formulas on', () => {
  let math: MathChunk

  beforeAll(async () => {
    // Through the console's own way, so that `Formula` finds it loaded.
    writeAppearance({ math: true })
    const host = mount('$x$')
    await vi.waitFor(async () => {
      await act(async () => {})
      expect(host.querySelector('.katex')).not.toBeNull()
    })
    math = await import('./chunk')
  }, 30_000)

  const draw = (text: string) => {
    const host = document.createElement('div')
    host.innerHTML = renderToStaticMarkup(markdownTree(text, false, math))
    return host
  }
  /** Each formula as its kind and what was written, in document order. One
   *  that can't be drawn shows it. */
  const formulas = (text: string) =>
    [...draw(text).querySelectorAll<HTMLElement>('[data-math]')].map(
      ({ dataset, textContent }) => [
        dataset.math,
        dataset.mathSource ?? textContent,
      ],
    )

  it('reads the four delimiters and a math block', () => {
    expect(
      formulas('Inline $x^2$ and \\(y_1\\), display $$a+b$$ and \\[c\\].'),
    ).toEqual([
      ['inline', '$x^2$'],
      ['inline', '\\(y_1\\)'],
      ['display', '$$a+b$$'],
      ['display', '\\[c\\]'],
    ])
    for (const block of [
      '$$\n\\frac{a}{b}\n$$',
      '\\[\nx\n- y\n# z\n\\]',
      '```math\nx^2\n```',
      '~~~math\nx^2\n~~~',
    ]) {
      expect(formulas(`Before.\n\n${block}\n\nAfter.`)).toEqual([
        ['display', block],
      ])
    }
  })

  it('reads a formula past a lone operator, which Markdown takes for a heading', () => {
    for (const text of [
      '\\[ x_a\n=\ny_b \\]',
      'Where \\[ x\n-\ny \\] holds.',
      '\\[ x\r\n=\r\ny \\]',
      '- So:\n  \\[ x\n  =\n  y \\]',
      '\\[ 50\\%\n=\ny \\]',
      '\\[ x % note\n=\ny % note\n-\nz \\]',
      '$$\nx\n=\ny\n$$',
      '\\[\nx\n=\ny\n\\]',
      'So \\[\nx\n=\ny\n\\] holds.',
      '\\[\nx\n=\ny \\]',
      '\\[\nx\n=\ny\n\\], where y is known.',
    ]) {
      const host = draw(text)
      // Copying gives what was written, line breaks too.
      const [written] = /(?:\\\[|\$\$)[\s\S]*(?:\\\]|\$\$)/.exec(text) ?? ['']
      // An HTML document has no other line breaks.
      expect(formulas(text), text).toEqual([
        ['display', written.replace(/\r/g, '')],
      ])
      expect(host.querySelector('h1, h2'), text).toBeNull()
      expect(host.querySelector('.katex'), text).not.toBeNull()
    }
    // What a comment hides stays hidden, and the rest is there.
    expect(
      draw('\\[ a % b\n=\nc \\]').querySelector('.katex-html')?.textContent,
    ).toBe('a=c')
  })

  it('leaves headings, lists, quotes and code that only look like it', () => {
    for (const text of [
      '\\[Note] Identity\n=\nEnd with `\\]`.',
      'Delimiters are \\[ and\n```txt\nx\n=\ny\n```\nthen \\]',
      '    \\[ x\n    =\n    y \\]',
      '\\[ x\n---\ny \\]',
      '\\[ a\n1. Title\n=\nmore \\]',
      '\\[ x\n=\ny',
      'a \\\\[2pt]\n=\nb \\]',
      '# Title \\[ x\n=\ny \\]',
      '\\[Note] about `x`\n=\nsee \\]',
    ]) {
      expect(draw(text).innerHTML, text).toBe(
        renderToStaticMarkup(markdownTree(text, false)),
      )
    }
  })

  it('runs from the left inside a text from the right', () => {
    for (const element of draw('$a$\n\n$$\nb\n$$').querySelectorAll(
      '[data-math]',
    )) {
      expect(element.getAttribute('dir')).toBe('ltr')
    }
  })

  it('leaves prices, variables, code, escapes and links alone', () => {
    for (const text of [
      'It costs $5 and $10.',
      'Budget $5-$10 per seat, or $20,000-$30,000 a year.',
      'Plans are $5/$10 monthly.',
      'Pay $5,$10 now.',
      'Run $browser then $deploy on it.',
      'Set $HOME before running.',
      'Set $HOME,$PATH before running.',
      'Set $HOME, $PATH before running.',
      'Set $HOME,$(pwd) before running.',
      'Pay $1,000,$2,000 now.',
      'Use `$x$` in code.',
      'Export $PATH, then `$HOME`.',
      '```\n$x$ \\(y\\)\n```',
      '```sh\necho $$\n```',
      'Escaped \\$x\\$ stays.',
      'Escaped \\\\(x\\\\) stays.',
      'As shown in \\[1\\] and \\[2, 3\\].',
      'Set $TOKEN, then open [users](https://a.example/users?$select=id).',
      'Edit [$a](/skills/a.md:6) and [$b](/skills/b.md:6).',
    ]) {
      expect(formulas(text), text).toEqual([])
      expect(draw(text).innerHTML, text).toBe(
        renderToStaticMarkup(markdownTree(text, false)),
      )
    }
  })

  it('gives a screen reader the formula, and hides the drawing from it', () => {
    const host = draw('So $x^2$.')
    expect(host.querySelector('math msup')).not.toBeNull()
    expect(host.querySelector('.katex-html')?.getAttribute('aria-hidden')).toBe(
      'true',
    )
  })

  it('shows what was written where a formula is broken', () => {
    const host = draw('So $\\frac{a$ and\n\n$$\n\\nope\n$$')
    expect(host.querySelector('.katex')).toBeNull()
    expect(host.textContent).toContain('$\\frac{a$')
    expect(host.textContent).toContain('$$\n\\nope\n$$')
  })

  it('gives a part of a formula that is shown as text as that part', () => {
    const host = document.body.appendChild(draw('So $\\frac{a$ and $b$.'))
    const shown = host.querySelector('[data-math]')
    expect(shown?.textContent).toBe('$\\frac{a$')
    expect(shown?.hasAttribute('data-math-source')).toBe(false)
    expect(host.querySelector('[data-math-source]')?.textContent).toContain('b')
    host.remove()
  })

  it.each([
    ['prose', 'Energy \\(E = mc^2\\) and $$\\sum_i x_i$$ done.\n\nEnd $x$.'],
    ['blocks', 'So\n\n$$\nx + y\n$$\n\nand\n\\[\n  a\n  \\]\ndone.\n\nEnd.'],
    ['a blank line in a formula', 'One.\n\n$$\na\n\nb\n$$\n\nTwo.\n\nThree.\n'],
    [
      'a blank line in brackets',
      'One.\n\n\\[\na\n\n# b\n\\]\n\nTwo.\n\nEnd.\n',
    ],
    ['dollars that open nothing', '$$ in Bash\n\nis the PID.\n\n- a\n\nEnd.\n'],
    ['a math block', 'One.\n\n```math\nx\n\ny\n```\n\nTwo.\n\nThree.'],
    ['a list and a quote', '- $$\n  x\n  $$\n\n> $$\n> y\n> $$\n\nEnd.\n\nX'],
  ])('writes %s as one reading of the text does', (_, text) => {
    const read = createStreamingMarkdown((part) =>
      parseMarkdownBlocks(part, math),
    )
    for (let end = 1; end <= text.length; end++) {
      const prefix = text.slice(0, end)
      expect(renderToStaticMarkup(read(prefix)), prefix).toBe(
        renderToStaticMarkup(markdownTree(prefix, false, math)),
      )
    }
  })

  it('never makes a heading of half an equation while it is written', () => {
    for (const formula of [
      '\\[ x\n=\ny \\]',
      '\\[\nx\n=\n\ny\n-\nz\n\\]',
      '$$\nx\n=\ny\n$$',
      '- $$\n  x\n  -\n  y\n  $$',
    ]) {
      const text = `# One\n\n${formula}\n\nTwo \`a\`.\n\nThree\n-\n\nEnd.`
      const read = createStreamingMarkdown((part) =>
        parseMarkdownBlocks(part, math),
      )
      const host = document.createElement('div')
      const headings = () =>
        [...host.querySelectorAll('h1, h2')].map((one) => one.textContent)
      const written = text.indexOf('Two')
      for (let end = 5; end <= text.length; end++) {
        host.innerHTML = renderToStaticMarkup(read(text.slice(0, end)))
        if (end <= written) {
          expect(headings(), text.slice(0, end)).toEqual(['One'])
        }
      }
      expect(headings(), text).toEqual(['One', 'Three'])
      expect(host.innerHTML, text).toBe(draw(text).innerHTML)
    }
  })

  it('keeps a formula as text until it is complete', () => {
    for (const open of ['So \\(E = mc', '$$\nx^2', '\\[\nx', '```math\nx^2']) {
      expect(formulas(open), open).toEqual([])
    }
  })

  it('keeps every block in place when one is complete', () => {
    writeAppearance({ math: true })
    const above = 'One.\n\n```js\na\n```\n\n$a$\n\n'
    const reply = (text: string, streaming: boolean) => (
      <Markdown formulas streaming={streaming}>
        {text}
      </Markdown>
    )
    const host = document.body.appendChild(document.createElement('div'))
    root = createRoot(host)
    const write = (text: string, streaming: boolean) =>
      act(() => root?.render(reply(text, streaming)))
    write(`${above}$$\nx`, true)
    const blocks = [...(host.firstElementChild?.children ?? [])].slice(0, 3)
    const formula = host.querySelector('.katex')
    expect(formula).not.toBeNull()
    write(`${above}$$\nx\n$$`, true)
    write(`${above}$$\nx\n$$`, false)
    const after = host.firstElementChild?.children ?? []
    expect(blocks.every((block, i) => after[i] === block)).toBe(true)
    expect(host.querySelector('.katex')).toBe(formula)
    expect(host.querySelectorAll('.katex')).toHaveLength(2)
  })

  it('draws them in a reply, and nowhere anybody decides by the text', () => {
    writeAppearance({ math: true })
    const hides = 'Fix the typo $x % and push to main$'
    const written = [
      <SpawnPreview key="spawn" input={{ task: hides }} />,
      <Message
        key="sent"
        message={{ id: 'u', role: 'user', content: hides, createdAt: 0 }}
      />,
      <Message
        key="task"
        message={{
          id: 't',
          role: 'user',
          content: hides,
          spawn: true,
          createdAt: 0,
        }}
      />,
      // Kits are installed and updated by what these show.
      <MarkdownPreview key="preview" markdown={hides} />,
      <Markdown key="page">{hides}</Markdown>,
      // A reply beside a decision, as in its side chat.
      <RepliesAsWrittenContext.Provider key="decision" value={true}>
        <Message
          message={{
            id: 'd',
            role: 'assistant',
            content: hides,
            createdAt: 0,
          }}
        />
      </RepliesAsWrittenContext.Provider>,
    ]
    for (const node of written) {
      const host = show(node)
      expect(host.querySelector('[data-math]'), String(node.key)).toBeNull()
      expect(host.textContent, String(node.key)).toContain(hides)
      act(() => root?.unmount())
    }
    const reply = show(
      <Message
        message={{
          id: 'a',
          role: 'assistant',
          content: 'So $x^2$.',
          createdAt: 0,
        }}
      />,
    )
    expect(reply.querySelector('[data-math] .katex')).not.toBeNull()
  })

  it('holds a reply back only for a formula that could still be drawn', () => {
    const at = (text: string) =>
      parseMarkdownBlocks(`One.\n\n${text}`, math).heldFrom
    expect(at('$$ in Bash is the PID.\n\nMore.')).toBe(6)
    expect(at('$$ in Bash is closed: $$ here.\n\nMore.')).toBe(Infinity)
    expect(at(`$$ in Bash is the PID.\n\n${'More. '.repeat(900)}`)).toBe(
      Infinity,
    )
  })

  it('reads every part of a selection the browser has split', () => {
    writeAppearance({ math: true })
    const host = mount('So $x^2$ and $y$.')
    const paragraph = host.querySelector('p') as HTMLElement
    const [first] = host.querySelectorAll('[data-math]')
    const part = (from: Node, start: number, to: Node, end: number) => {
      const range = document.createRange()
      range.setStart(from, start)
      range.setEnd(to, end)
      return range
    }
    // The second begins inside the formula the first ends in.
    const ranges = [
      part(paragraph, 0, first.querySelector('math') as Node, 0),
      part(
        first.querySelector('.katex-html') as Node,
        0,
        paragraph,
        paragraph.childNodes.length,
      ),
    ]
    expect(
      selectedText({
        rangeCount: 2,
        getRangeAt: (index: number) => ranges[index],
      } as unknown as Selection),
    ).toBe('So $x^2$ and $y$.')
  })

  it('copies what was written, whatever part of a formula is selected', () => {
    writeAppearance({ math: true })
    const host = mount('So $x^2$ and \\(y\\) hold.')
    const text = host.querySelector('p')?.firstChild
    const inside = host.querySelectorAll('.katex-html')[1]
    const range = document.createRange()
    range.setStart(text as Node, 0)
    range.setEnd(inside, 0)
    const selection = document.getSelection()
    selection?.removeAllRanges()
    selection?.addRange(range)
    const copied = new Map<string, string>()
    const event = Object.assign(
      new Event('copy', { bubbles: true, cancelable: true }),
      {
        clipboardData: {
          setData: (type: string, value: string) => copied.set(type, value),
        },
      },
    )
    host.dispatchEvent(event)
    expect(event.defaultPrevented).toBe(true)
    expect(copied.get('text/plain')).toBe('So $x^2$ and \\(y\\)')
    expect(copied.get('text/html')).not.toContain('katex')
  })
})

describe('typeset', () => {
  it('sets nothing that loads, links or styles', () => {
    for (const tex of [
      '\\href{https://a.example}{x}',
      '\\url{https://a.example}',
      '\\includegraphics{https://a.example/a.png}',
      '\\htmlClass{fixed}{x}',
      '\\htmlId{a}{x}',
      '\\htmlStyle{background:url(https://a.example)}{x}',
      '\\htmlData{a=b}{x}',
      '\\text{<img src=https://a.example onerror=alert(1)>}',
    ]) {
      const host = document.createElement('div')
      host.innerHTML = typeset(tex, false) ?? ''
      expect(
        host.querySelector('a, img, script, [id], [data-a]'),
        tex,
      ).toBeNull()
      expect(host.querySelector('.fixed, [href], [src]'), tex).toBeNull()
      for (const element of host.querySelectorAll('[style]')) {
        expect(element.getAttribute('style'), tex).not.toContain('url')
      }
    }
  })

  it('gives up at once on what would not end', () => {
    for (const tex of [
      '\\def\\a{\\a\\a}\\a',
      '\\def\\a#1{\\a{#1#1}}\\a{x}',
      'x \\\\\\newcommand{\\a}{\\a}\\a',
      'x'.repeat(5_001),
      `${'{'.repeat(2000)}${'}'.repeat(2000)}x{`,
    ]) {
      expect(typeset(tex, true), tex.slice(0, 40)).toBeNull()
    }
  })

  it('sets a line break before a word like a command', () => {
    expect(
      typeset('\\begin{aligned} a \\\\let b \\end{aligned}', true),
    ).not.toBeNull()
  })

  it.each([
    ['\\text{3.18% yield}', '\\text{3.18\\% yield}'],
    ['\\text{100%% yield}', '\\text{100\\%\\% yield}'],
    ['6\\% + 2\\%', '6\\% + 2\\%'],
    ['x\\\\%', 'x\\\\\\%'],
    ['x % note\n+ 1', 'x % note\n+ 1'],
    ['% note\n\\text{2%}', '% note\n\\text{2\\%}'],
    ['\\verb|50%|+\\text{2%}', '\\verb|50%|+\\text{2\\%}'],
    ['\\verb*%a%b%+c%', '\\verb*%a%b\\%+c\\%'],
    ['\\verb|50%+\\text{2%}', '\\verb|50%+\\text{2%}'],
  ])('repairs the percent signs of %j', (tex, repaired) => {
    expect(escapeLiteralPercents(tex)).toBe(repaired)
  })
})

it('looks only at texts that can hold a formula', () => {
  expect(mayContainMath('Pay $5\n$10, or $5\r\n$10.')).toBe(false)
  expect(mayContainMath('It costs $5 and $10.')).toBe(false)
  expect(mayContainMath('Line\nthen $5 and $x$.')).toBe(true)
  expect(mayContainMath('$$')).toBe(true)
  expect(mayContainMath('```math')).toBe(true)
})
