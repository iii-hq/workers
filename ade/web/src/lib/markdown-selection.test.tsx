// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MessageList } from '@/components/chat/MessageList'
import { PlacedChipsContext } from '@/components/chat/PlacedChips'
import { markChips } from '@/lib/attachments/chip-marks'
import { FileNavigationContext } from '@/lib/file-navigation'
import { Markdown } from '@/lib/markdown'
import { copyMarkedMarkdown, markedMarkdown } from '@/lib/markdown-selection'
import { setMentionRuntime } from '@/lib/mentions/runtime'
import type { Message } from '@/types/chat'

let container: HTMLDivElement
let root: Root
const pending = () => new Promise<never>(() => {})

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // Mentions keep looking up their names, and never ask an engine.
  setMentionRuntime({ listProviders: pending, search: pending, get: pending })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  document.getSelection()?.removeAllRanges()
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

const render = (children: ReactNode) =>
  act(async () =>
    root.render(
      <FileNavigationContext.Provider value={() => {}}>
        <section data-message-list="" onCopy={copyMarkedMarkdown}>
          {children}
        </section>
      </FileNavigationContext.Provider>,
    ),
  )

const reply = (text: string) => (
  <div data-message-row="">
    <header className="chat-agent-header">Agent</header>
    <Markdown>{text}</Markdown>
    <div className="chat-reply-footer-slot">12s 14:03</div>
  </div>
)

/** Where `words` stand on the page: their text and the place in it. */
function find(words: string): [Text, number] {
  const texts = document.createTreeWalker(container, NodeFilter.SHOW_TEXT)
  while (texts.nextNode()) {
    const text = texts.currentNode as Text
    const at = text.data.indexOf(words)
    if (at >= 0) return [text, at]
  }
  throw new Error(`"${words}" is not on the page`)
}

/** Mark from the first words to the last, or to right before `until`. */
function mark(from: string, to: string, until?: string) {
  const [start, at] = find(from)
  const [end, stop] = find(until ?? to)
  document
    .getSelection()
    ?.setBaseAndExtent(start, at, end, until ? stop : stop + to.length)
}

function markAll(element: Element | null) {
  if (element) document.getSelection()?.selectAllChildren(element)
}

const marked = () => markedMarkdown(document.getSelection())

function copy(target: EventTarget) {
  const flavors = new Map<string, string>()
  const event = new Event('copy', { bubbles: true, cancelable: true })
  Object.defineProperty(event, 'clipboardData', {
    value: {
      setData: (type: string, data: string) => flavors.set(type, data),
    },
  })
  target.dispatchEvent(event)
  return { answered: event.defaultPrevented, flavors }
}

const TABLE =
  '| Name | Role |\n| :--- | ---: |\n| Ada | Engineer |\n| Bob | Designer |'
const CODE = '```bash\n  first\n\nsecond\n```'

it('keeps the name of a picture that stands in a sentence', async () => {
  const chips = ['shop_v2.png · 45 kb', 'b.png'].map((name, index) => ({
    id: String(index),
    name,
    size: 1,
    type: 'image/png',
  }))
  const text = markChips('Make  look like **this**: ', [
    { index: 0, offset: 5 },
    { index: 1, offset: 26 },
  ])
  await render(
    <PlacedChipsContext.Provider value={{ chips }}>
      {reply(text)}
    </PlacedChipsContext.Provider>,
  )
  mark('Make', 'b.png')
  expect(marked()?.text).toBe('Make shop_v2.png look like **this**: b.png')
  const { flavors } = copy(find('Make')[0])
  expect(flavors.get('text/html')).toContain('Make shop_v2.png look like')
  expect(flavors.get('text/html')).toContain('b.png')
})

it('takes a picture only where something of it is marked', async () => {
  await render(reply('Before\n\n![Sales](https://stranger.example/a.png)'))
  const [start] = find('Before')
  const chip = container.querySelector('[data-image-chip]') as Element
  const first = document
    .createTreeWalker(chip, NodeFilter.SHOW_TEXT)
    .nextNode() as Text
  const select = document.getSelection()
  select?.setBaseAndExtent(start, 0, first, 0)
  expect(marked()?.text).toBe('Before')
  select?.setBaseAndExtent(start, 0, first, 1)
  expect(marked()?.text).toBe(
    'Before\n\n![Sales](https://stranger.example/a.png)',
  )
})

it.each([
  ['x __a__**b** y', 'x **ab** y'],
  ['x _a_*b* y', 'x *ab* y'],
  ['x **a**_b_ y', 'x **a***b* y'],
  [
    'x [https://e.com/a*b*c](https://e.com/a*b*c) y',
    'x [https://e.com/a*b*c](https://e.com/a*b*c) y',
  ],
])('copies %s so that it reads the same again', async (text, copied) => {
  await render(reply(text))
  const shown = container.querySelector('p')?.textContent
  mark('x', 'y')
  expect(marked()?.text).toBe(copied)
  await render(reply(copied))
  expect(container.querySelector('p')?.textContent).toBe(shown)
})

describe('a marked part of a reply', () => {
  // T3 Code's cases, with what iii shows for them.
  it.each([
    [
      'plain words',
      'Use 5 \\* x - or \\`1. this',
      '5',
      '`1.',
      '5 * x - or `1.',
    ],
    [
      'words inside bold',
      'So **very bold words** here',
      'bold',
      'words',
      'bold words',
    ],
    [
      'part of code in a line',
      'Read `items[0]*_x` now',
      'items',
      '*_',
      'items[0]*_',
    ],
    ['part of a heading', '# One two\n\nText', 'two', 'two', 'two'],
    ['one item', '- one two\n- three', 'one', 'two', 'one two'],
    [
      "a heading's words",
      '## One `two` three\n\nx',
      'One',
      'three',
      'One `two` three',
    ],
    [
      'one item with bold in it',
      '- one **two**\n- three',
      'one',
      'two',
      'one **two**',
    ],
    ['one quoted line', '> quoted words', 'words', 'words', 'words'],
    [
      'bold cut in two',
      'So **very bold words** here',
      'bold',
      'here',
      '**bold words** here',
    ],
    [
      'a space left in bold',
      'So **very bold** here',
      'So',
      'very ',
      'So **very** '.trim(),
    ],
    [
      'a link in a line',
      'See [the docs](https://example.com/a) now',
      'See',
      'now',
      'See [the docs](https://example.com/a) now',
    ],
    [
      'a link on from its middle',
      'See [the docs](https://example.com/a) now',
      'docs',
      'now',
      '[docs](https://example.com/a) now',
    ],
    [
      'a bare address',
      'See https://example.com/a, then go',
      'See',
      'go',
      'See https://example.com/a, then go',
    ],
    [
      'what looks like Markdown',
      'a **b**\n\n\\- c\n\n\\# d\n\n1\\. e\n\n\\* f',
      'a',
      'f',
      'a **b**\n\n\\- c\n\n\\# d\n\n1\\. e\n\n\\* f',
    ],
    [
      'no table where none was',
      'a | b\n\\---|---\n\nend',
      'a |',
      'end',
      'a | b\n\\---|---\n\nend',
    ],
    [
      'a line break',
      'one  \ntwo **b**\n\nend',
      'one',
      'end',
      'one  \ntwo **b**\n\nend',
    ],
    [
      'headings',
      '# One `x`\n\n## Two \\#\n\nend',
      'One',
      'end',
      '# One `x`\n\n## Two \\#\n\nend',
    ],
    ['a rule', 'a\n\n---\n\nb', 'a', 'b', 'a\n\n---\n\nb'],
    [
      'numbers from the second item',
      '10. First\n11. Second\n12. Third\n\nAfter.',
      'Second',
      'After.',
      '11. Second\n12. Third\n\nAfter.',
    ],
    ['numbers that jump', '1. A\n2. B\n7. C\n8. D', 'B', 'C', '2. B\n7. C'],
    [
      'an inner list on its own',
      '- outer\n  - child a\n  - child b',
      'child a',
      'child b',
      '- child a\n- child b',
    ],
    [
      'a list from its middle, and on',
      '1. Outer\n2. Next\n   1. Inner\n   2. Deeper\n\nAfter.',
      'Deeper',
      'After.',
      '2. Deeper\n\nAfter.',
    ],
    [
      'nesting',
      '- outer\n  - child a\n    1. deep\n- next',
      'outer',
      'next',
      '- outer\n  - child a\n    1. deep\n- next',
    ],
    [
      'loose items',
      '- one\n\n  more\n\n- two',
      'one',
      'two',
      '- one\n\n  more\n\n- two',
    ],
    [
      'tasks from inside the first',
      '- [x] Ship\n- [ ] Test',
      'hip',
      'Test',
      '- [x] hip\n- [ ] Test',
    ],
    [
      'a quote over two lines',
      '> first line\n>\n> second line',
      'line',
      'second line',
      '> line\n>\n> second line',
    ],
    [
      'a list in a quote',
      '> - item a\n> - item b',
      'item a',
      'item b',
      '> - item a\n> - item b',
    ],
    [
      'a quote in a quote',
      '> outer\n>\n> > inner one\n> >\n> > inner two',
      'inner one',
      'two',
      '> > inner one\n> >\n> > inner two',
    ],
    ['a whole table', TABLE, 'Name', 'Designer', TABLE],
    ['part of one cell', TABLE, 'gin', 'gin', 'gin'],
    [
      'whole rows for two cells',
      TABLE,
      'gineer',
      'Bob',
      '| Ada | Engineer |\n| :--- | ---: |\n| Bob | Designer |',
    ],
    [
      'rows and the words after them',
      `${TABLE}\n\nAfter`,
      'Designer',
      'After',
      '| Bob | Designer |\n| :--- | ---: |\n\nAfter',
    ],
    ['lines of one code block', CODE, 'first', 'second', 'first\n\nsecond'],
    [
      'a code block between words',
      `Run\n\n${CODE}\n\nthen`,
      'Run',
      'then',
      `Run\n\n${CODE}\n\nthen`,
    ],
    [
      'a code block in a list',
      '1. Run\n   ```js\n   a()\n\n\n     b()\n   ```\n2. Look',
      'Run',
      'Look',
      '1. Run\n   ```js\n   a()\n\n\n     b()\n   ```\n2. Look',
    ],
    [
      'a fence in a fence',
      'See\n\n````md\n```js\n```\n````\n\nend',
      'See',
      'end',
      'See\n\n````md\n```js\n```\n````\n\nend',
    ],
  ])('keeps %s', async (_what, source, from, to, text) => {
    await render(reply(source))
    mark(from, to)
    expect(marked()?.text).toBe(text)
  })

  it.each([
    ['a heading', '## Title\n\nNext', 'Title', 'Next', 'Title'],
    ['a paragraph', 'One line\n\n- item', 'One', 'item', 'One line'],
    ['a cell', TABLE, 'Ada', 'Engineer', 'Ada'],
    ['a line of code', CODE, 'first', 'second', 'first\n'],
  ])(
    'ignores the start of the next block after %s',
    async (_what, source, from, until, text) => {
      await render(reply(source))
      mark(from, '', until)
      expect(marked()?.text).toBe(text)
    },
  )

  it('keeps the indentation of whole lines and leaves the last line end', async () => {
    await render(reply(CODE))
    markAll(container.querySelector('pre code'))
    expect(marked()?.text).toBe('  first\n\nsecond')
  })

  it.each([
    'Ask @fn(shell::exec) about #file(src/a.ts:3-9) with /skill:review please',
    'Open `src/app.ts`, [the app](src/app.ts:12) and @kanban(id="card-1") now',
    'Look ![Sales](https://stranger.example/a.png) here',
    'Look ![Sales](/a.png) here',
    'Draw\n\n```mermaid\ngraph TD\n```\n\nhere',
    'A claim[^why] here\n\n[^why]: First.\n\n    Second.',
  ])('keeps what iii draws: %s', async (source) => {
    await render(reply(source))
    markAll(container.querySelector('[data-markdown]'))
    expect(marked()?.text).toBe(source)
  })

  it.each([
    [
      'See [the docs](https://example.com/a) now',
      'the docs',
      '<a href="https://example.com/a">the docs</a>',
    ],
    ['So **very bold** here', 'very bold', '<strong>very bold</strong>'],
    ['Read `a < b` now', 'a < b', '<code>a &lt; b</code>'],
    ['Plain a < b words', 'a < b', 'a &lt; b'],
  ])('gives the look with the words alone: %s', async (source, words, html) => {
    await render(reply(source))
    mark(words, words)
    expect(marked()).toEqual({ text: words, html })
  })

  it('asks no host for a picture the person has not loaded', async () => {
    await render(reply('Look ![Sales](https://stranger.example/a.png) here'))
    markAll(container.querySelector('[data-markdown]'))
    expect(marked()?.html).toBe('Look Sales here')
  })

  it('gives clean HTML', async () => {
    await render(
      reply(
        [
          '## A & B',
          '',
          '3. [docs](https://example.com/?a=1&b=2) and [file](src/a.ts)',
          '4. `<b>` for @fn(shell::exec)',
          '',
          '| L | R |',
          '| --- | ---: |',
          '| a<br>b | **c** |',
          '',
          '```js',
          'a < b',
          '```',
          '',
          'end',
        ].join('\n'),
      ),
    )
    markAll(container.querySelector('[data-markdown]'))
    expect(marked()?.html.replace(/>\s+</g, '><')).toBe(
      [
        '<h2>A &amp; B</h2>',
        '<ol><li value="3"><a href="https://example.com/?a=1&amp;b=2">docs</a> and file</li>',
        '<li value="4"><code>&lt;b&gt;</code> for shell::exec</li></ol>',
        '<table border="1"><thead><tr><th>L</th><th style="text-align:right">R</th></tr></thead>',
        '<tbody><tr><td>a<br>b</td><td style="text-align:right"><strong>c</strong></td></tr></tbody></table>',
        '<pre><code>a &lt; b</code></pre>',
        '<p>end</p>',
      ].join(''),
    )
  })
})

describe('a mark over a chat', () => {
  it('takes the messages in order, without names, times and buttons', async () => {
    await render(
      <>
        {reply('- one\n- two')}
        {reply(`three\n\n${CODE}`)}
        {reply('four **five** six')}
      </>,
    )
    mark('two', 'five')
    expect(marked()?.text).toBe(`- two\n\nthree\n\n${CODE}\n\nfour **five**`)
  })

  it('begins at a name and ends at a time without them', async () => {
    await render(reply('one **two**'))
    mark('Agent', '14:03')
    expect(marked()?.text).toBe('one **two**')
  })

  it.each([
    ['an opened thought', '<p>I should look</p>', null],
    ['an error', '<p role="alert">It failed</p>', null],
    [
      'a folded thought',
      '<p aria-hidden="true" inert>I should look</p>',
      'a\n\nb',
    ],
    ['a call that is one line', '<button>Ran ls</button>', 'a\n\nb'],
  ])('loses no words between two replies: %s', async (_what, html, text) => {
    await render(
      <>
        {reply('a')}
        {/* biome-ignore lint/security/noDangerouslySetInnerHtml: the test's own */}
        <div data-message-row="" dangerouslySetInnerHTML={{ __html: html }} />
        {reply('b')}
      </>,
    )
    markAll(container.querySelector('[data-message-row]'))
    const [end, at] = find('b')
    const { anchorNode, anchorOffset } = document.getSelection() as Selection
    document
      .getSelection()
      ?.setBaseAndExtent(anchorNode as Node, anchorOffset, end, at + 1)
    expect(marked()?.text ?? null).toBe(text)
  })

  it('loses no words after the list either', async () => {
    await render(reply('one **two**'))
    const after = document.createElement('p')
    after.textContent = 'a draft'
    container.append(after)
    mark('one', 'draft')
    expect(marked()).toBeNull()
    mark('one', '', 'a draft')
    expect(marked()?.text).toBe('one **two**')
  })

  it('takes a Markdown block shown as its finished text once', async () => {
    await render(
      <div data-message-row="">
        <div data-markdown="">
          <p>before</p>
          <div data-code-block="" data-language="md">
            <Markdown>{'## Title\n\n```\ncode\n```'}</Markdown>
          </div>
          <p>after</p>
        </div>
      </div>,
    )
    mark('before', 'after')
    expect(marked()?.text).toBe('before\n\n## Title\n\n```\ncode\n```\n\nafter')
  })

  // What md/notes draws for `> [!WARNING]`.
  const note = (
    <div data-message-row="">
      <div data-markdown="">
        <p>before</p>
        <div role="note" data-markdown-note="warning">
          <span aria-hidden="true" />
          <p data-markdown-note-title="">Warning</p>
          <p>Mind **this**</p>
          <p>and that</p>
        </div>
      </div>
    </div>
  )

  it.each([
    [
      'before',
      'that',
      'before\n\n> [!WARNING]\n> Mind \\*\\*this\\*\\*\n>\n> and that',
    ],
    ['Warning', 'Mind', '> [!WARNING]\n> Mind'],
    ['Mind', 'that', '> [!WARNING]\n> Mind \\*\\*this\\*\\*\n>\n> and that'],
    ['and', 'that', 'and that'],
  ])("keeps a note's marker, from %s to %s", async (from, to, text) => {
    await render(note)
    mark(from, to)
    expect(marked()?.text).toBe(text)
  })

  it("leaves a note's title on its own to the browser", async () => {
    await render(note)
    mark('Warning', 'Warning')
    expect(marked()).toBeNull()
    mark('Warning', 'that')
    expect(marked()?.html).toBe(
      '<blockquote><p><strong>Warning</strong></p><p>Mind **this**</p><p>and that</p></blockquote>',
    )
  })

  it("keeps all of a fence's first line where the block says it", async () => {
    await render(
      <div data-message-row="">
        <div data-markdown="">
          <p>see</p>
          <div
            data-code-block=""
            data-language="ts"
            data-fence={'ts title="src/a.ts"'}
          >
            <pre>a()</pre>
          </div>
        </div>
      </div>,
    )
    mark('see', 'a()')
    expect(marked()?.text).toBe('see\n\n```ts title="src/a.ts"\na()\n```')
  })

  it('joins the ranges Firefox makes around a pill or a button', async () => {
    await render(reply('Ask @fn(shell::exec) about **it** now'))
    const range = (from: string, to: string) => {
      const made = document.createRange()
      made.setStart(...find(from))
      const [end, at] = find(to)
      made.setEnd(end, at + to.length)
      return made
    }
    const selection = (...ranges: Range[]) =>
      ({
        isCollapsed: false,
        rangeCount: ranges.length,
        getRangeAt: (index: number) => ranges[index],
      }) as unknown as Selection
    expect(
      markedMarkdown(selection(range('Ask', 'Ask '), range(' about', 'now')))
        ?.text,
    ).toBe('Ask @fn(shell::exec) about **it** now')
    // Two marks made with the Ctrl key, with words between them.
    expect(
      markedMarkdown(selection(range('Ask', 'Ask '), range('it', 'now'))),
    ).toBeNull()
  })

  it('is answered with both flavors', async () => {
    await render(reply('See **this** now'))
    mark('See', 'now')
    const { answered, flavors } = copy(find('See')[0])
    expect(answered).toBe(true)
    expect(flavors.get('text/plain')).toBe('See **this** now')
    expect(flavors.get('text/html')).toBe(
      '<meta charset="utf-8">See <strong>this</strong> now',
    )
  })

  it.each([
    ['<textarea></textarea>', false],
    ['<div contenteditable></div>', false],
    ['<div contenteditable="plaintext-only"></div>', false],
    ['<div contenteditable="false"></div>', true],
  ])('leaves the field %s alone: %s', async (html, answered) => {
    await render(reply('See **this** now'))
    mark('See', 'now')
    const list = container.querySelector('section') as Element
    list.insertAdjacentHTML('beforeend', html)
    expect(copy(list.lastElementChild as Element).answered).toBe(answered)
  })

  it('leaves a copy alone that somebody answered', async () => {
    await render(reply('See **this** now'))
    mark('See', 'now')
    const stop = (event: Event) => event.preventDefault()
    const target = find('See')[0]
    target.addEventListener('copy', stop)
    expect(copy(target).flavors.size).toBe(0)
  })

  it('leaves what begins or ends outside of Markdown to the browser', async () => {
    await render(
      <>
        <div data-message-row="">Ran a command</div>
        {reply('first **reply**')}
        <div data-message-row="">its output</div>
        <div data-message-row="">
          <div data-iii-ui="memory">
            <Markdown>from a worker</Markdown>
          </div>
        </div>
      </>,
    )
    mark('Ran', 'first')
    expect(marked()).toBeNull()
    mark('first', 'output')
    expect(marked()).toBeNull()
    mark('from', 'worker')
    expect(marked()).toBeNull()
    // Only up to the row's start: nothing of it is marked.
    mark('first', '', 'its output')
    expect(marked()?.text).toBe('first **reply**')
    // Around the whole list: Select all, which isn't ours.
    markAll(document.body)
    expect(marked()).toBeNull()
  })

  it('leaves Markdown outside a chat to the browser', async () => {
    await act(async () => root.render(<Markdown>some **page**</Markdown>))
    mark('some', 'page')
    expect(marked()).toBeNull()
  })

  it('works in the real list', async () => {
    const messages: Message[] = [
      { id: 'u1', role: 'user', content: 'Show **me**', createdAt: 0 },
      {
        id: 'a1',
        role: 'assistant',
        content: '1. This\n2. That',
        createdAt: 0,
      },
    ]
    await act(async () => root.render(<MessageList messages={messages} />))
    mark('Show', 'That')
    const { answered, flavors } = copy(find('Show')[0])
    expect(answered).toBe(true)
    expect(flavors.get('text/plain')).toBe('Show **me**\n\n1. This\n2. That')
  })
})
