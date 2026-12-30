// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { InertMarkdown } from '@/lib/inert-markdown'
import { Markdown } from '@/lib/markdown'

const PNG = 'data:image/png;base64,iVBORw0KGgo='

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

const render = (text: string, attachments?: Record<string, string>) =>
  act(async () =>
    root.render(
      <InertMarkdown attachments={attachments}>{text}</InertMarkdown>,
    ),
  )
const all = (selector: string, name: string) =>
  [...container.querySelectorAll(selector)].map((el) => el.getAttribute(name))

describe('Markdown from a file', () => {
  it.each([
    '![a](/ui-files/stories/x)',
    '![a](plot.png)',
    '![a](//localhost:3000/ui-files/x)',
    '![a](https://example.com/ x)\n\n[a]: /ui-files/stories/x',
    '![a](attachment: x)\n\n[a]: /ui-files/stories/x',
    '![a](https://example.com/\n\n[a]: /ui-files/stories/x',
    '| ![a](https://example.com/ | b |\n| - | - |\n\n[a]: /ui-files/x',
    '- ![a](https://example.com/\n- b\n\n[a]: /ui-files/x',
    '![a\\](https://example.com/](/ui-files/stories/x)',
    '![a`](https://example.com/`](/ui-files/stories/x)',
    '![a<b c="](https://example.com/">](/ui-files/stories/x)',
    '![a<https://example.com/](https://example.com/>](/ui-files/stories/x)',
    '![a](http://example.com>@localhost:3113/ui-files/stories/x)',
    '![a](<http://example.com)@localhost:3113/ui-files/stories/x>)',
    '![a](<http://example.com @localhost:3113/ui-files/stories/x>)',
    '![a][b]\n\n[b]: /ui-files/stories/x',
    '![a](https&#58;//example.com/x.png)',
    '![a](attachment:gone.png)',
    '![a](data:text/html,x)',
    '![a](data:image/svg+xml;base64,PHN2Zy8+)',
    '![a](DATA:image/svg&#43;xml,<svg/>)',
    '![a](data:image/%73vg+xml,x)',
    '<img src="/ui-files/stories/a">',
    '[![a](/ui-files/stories/x)](https://example.com)',
  ])('loads no picture: %s', async (text) => {
    await render(text)
    expect(container.querySelector('img, [src], [srcset]')).toBeNull()
    expect(container.textContent).toContain('a')
  })

  it('draws the pictures that are in the text or came with it', async () => {
    await render(
      `![a](${PNG}) ![b](attachment:my%20plot.png) ![c](attachment:bad)`,
      { 'my plot.png': PNG, bad: '/ui-files/stories/x' },
    )
    expect(all('img', 'src')).toEqual([PNG, PNG])
  })

  it('shows a pasted picture and all of the text around it', async () => {
    const bytes = 'iVBORw0KGgo'.repeat(20_000)
    const picture = `data:image/png;base64,${bytes}=`
    await render(
      `# Encoder\n\n![image.png](${picture})\n\nThe encoder has **6 layers**.\n\n![again](${picture})`,
    )
    expect(all('img', 'src')).toEqual([picture, picture])
    expect(container.querySelector('strong')?.textContent).toBe('6 layers')
    expect(container.textContent).not.toContain('iVBOR')
    // Shown as text, it is all there.
    for (const text of [`\`${picture}\``, `\`\`\`css\n${picture}\n\`\`\``]) {
      await render(text)
      expect(container.querySelector('code')?.textContent?.trim()).toBe(picture)
    }
    // Named as the language of a block, too.
    await render(`\`\`\`${picture}\nx\n\`\`\``)
    expect(
      container.querySelector('[data-language]')?.getAttribute('data-language'),
    ).toBe(picture.toLowerCase())
    // Only the text around the pictures counts.
    await render(
      `${`![a](${picture})\n\n`.repeat(20)}${'word '.repeat(1800)}**end**`,
    )
    expect(container.querySelector('strong')?.textContent).toBe('end')
    await render(`${picture}\n\n${'*a_ '.repeat(3000)}`)
    expect(container.querySelector('pre')?.textContent).toContain(picture)
  })

  it('opens a pasted picture of ten million characters', async () => {
    const picture = `data:image/png;base64,${'A'.repeat(10_000_000)}`
    await render(`![a](${picture})\n\nand **more**`)
    expect(all('img', 'src')[0]?.length).toBe(picture.length)
    expect(container.querySelector('strong')?.textContent).toBe('more')
  }, 30_000)

  it.each([
    ['![Sales](plot.png)', 'Sales (picture not loaded: it is in another file)'],
    ['![](plot.png)', 'plot.png (picture not loaded: it is in another file)'],
    ['![S](attachment:gone.png)', 'S (picture missing from this file)'],
    [
      '![S](data:image/svg+xml;base64,AA)',
      'S (only PNG, JPEG, GIF and WebP pictures are shown here)',
    ],
    [
      '![S](https://kim@example.com:8/a.png)',
      'S (picture on example.com:8, not loaded)',
    ],
    ['![S](//example.com/a.png)', 'S (picture on example.com, not loaded)'],
  ])('says in words why a picture is missing: %s', async (text, words) => {
    await render(text)
    expect(container.textContent).toBe(words)
  })

  it('makes any other picture a link, and only its name inside a link', async () => {
    await render(
      '![Sales](https://example.com/a.png) [![badge](https://example.com/b.svg)](https://example.com/c)',
    )
    expect(all('a', 'href')).toEqual([
      'https://example.com/a.png',
      'https://example.com/c',
    ])
    expect(container.querySelector('a a')).toBeNull()
    expect(container.textContent).toContain('Sales')
    expect(container.textContent).toContain('badge')
  })

  it.each([
    'see @kanban(id="x")',
    'see &#64;kanban(id="x")',
    '@fn(shell::exec)',
    '#file(/etc/hosts)',
    '/skill:deploy',
    '`iii://storage/bucket/key`',
    '`src/main.ts`',
  ])('leaves a reference as text: %s', async (text) => {
    await render(text)
    expect(container.querySelector('button, a, [data-mention-name]')).toBeNull()
    expect(container.textContent).toBe(
      text.replaceAll('`', '').replace('&#64;', '@'),
    )
  })

  it('leads only to the web and to mail', async () => {
    await render(
      '[a](https://example.com) [b](mailto:kim@example.com) [c](/ui-files/x) [d](iii://storage/b/k) [e](javascript:alert(1)) [f](#x) [g](src/a.ts) [h](file:///etc/hosts) [i](//example.com)\n\nx[^1]\n\n[^1]: note',
    )
    expect(all('a', 'href')).toEqual([
      'https://example.com',
      'mailto:kim@example.com',
    ])
    expect(all('a', 'rel')).toEqual(Array(2).fill('noopener noreferrer'))
  })

  it('keeps code as it is written, and draws no diagram', async () => {
    const code = '@app.route("/x")\nvec![1, 2]'
    await render(
      `\`\`\`python\n${code}\n\`\`\`\n\n\`\`\`mermaid\ngraph TD\n\`\`\``,
    )
    const blocks = [...container.querySelectorAll('pre')]
    expect(blocks[0].textContent).toContain('@app.route("/x")')
    expect(container.textContent).not.toContain('\u200b')
    expect(blocks[1].textContent).toContain('graph TD')
  })

  it('shows code whose language is the name of something every object has', async () => {
    for (const language of ['constructor', '__proto__', 'toString']) {
      await render(`\`\`\`${language}\nlet a = 1\n\`\`\``)
      expect(container.querySelector('pre')?.textContent).toContain('let a = 1')
    }
  })

  it('shares nothing with a chat that shows the same text', async () => {
    const text = '![a](/ui-files/stories/x)'
    await act(async () => root.render(<Markdown>{text}</Markdown>))
    expect(all('img', 'src')).toEqual(['/ui-files/stories/x'])
    await render(text)
    expect(container.querySelector('img')).toBeNull()
  })

  it('says a long address once, not at every picture that names it', async () => {
    const pictures = '![][a]'.repeat(100)
    for (const address of [`http://${'x'.repeat(5000)}`, 'y'.repeat(5000)]) {
      await render(`[a]: ${address}\n\n${pictures}`)
      expect(container.textContent?.length).toBeLessThan(100 * 300)
      expect(container.textContent).toContain('not loaded')
    }
  })

  it('shows a table as its source when it has too many cells, and the text around it', async () => {
    const table = `| a | b |\n| - | - |\n${'| 1 | 2 |\n'.repeat(400)}`
    await render(`# Sales\n\n${table}\n\n| x | y |\n| - | - |\n| 3 | 4 |`)
    expect(container.querySelector('h1')?.textContent).toBe('Sales')
    expect(all('td', 'class')).toHaveLength(2)
    expect(container.textContent).toContain('too large to draw')
    expect(container.textContent).toContain('| 1 | 2 |')
    // Many tables that are each within the limit are not, together.
    const one = `${'|a'.repeat(10)}\n${'|-'.repeat(10)}\n${'|1'.repeat(10)}\n`
    await render(`${one}${`${'|1'.repeat(10)}\n`.repeat(20)}\n`.repeat(3))
    expect(container.querySelectorAll('table')).toHaveLength(2)
  })

  const wide = `${'|a'.repeat(30)}\n${'|-'.repeat(30)}\n`
  it.each([
    ['tables', `${wide}${'|\n'.repeat(12)}\n`],
    ['rows of a no-break space', `${wide}${'\u00a0\n'.repeat(12)}\n`],
    ['rows of a form feed', `${wide}${'\f\n'.repeat(12)}\n`],
    ['quotes in quotes', `${'>'.repeat(98)}x\n\n`],
    ['lists in lists', `${'- '.repeat(40)}x\n\n`],
    ['mail addresses', 'a@b.co '],
    ['web addresses', 'www.a.b '],
    ['links', '[a](https://a.b) '],
    ['pictures', '![](a) '],
    ['pictures from the web', '![](//a.b/c) '],
    ['pictures in the text', '![](data:image/png;base64,AA) '],
    ['checkboxes', '- [ ] a\n'],
    ['notes', '[^a]: x\n\n[^a] '],
    ['marks', '*a* `b` **c** ~~d~~ '],
    ['headings', '# a\n'],
    ['lines', 'a\\\nb\n\n---\n'],
    ['code in lists', '-     a\n'],
    ['small code blocks', '```js\na\n```\n'],
    ['shell code', '```sh\nls -a\n```\n'],
    ['code of many pieces', `\`\`\`js\n${','.repeat(400)}\n\`\`\`\n`],
    ['code by another name', `\`\`\`py\n${'1,'.repeat(200)}\n\`\`\`\n`],
    ['empty lines of code', `\`\`\`\n${'\n'.repeat(300)}\`\`\`\n`],
  ])(
    'draws no more than 1,500 elements of %s',
    async (_, unit) => {
      const most = Math.floor(9_900 / unit.length)
      let formatted = 0
      for (let times = most; times >= 1; times = Math.floor(times / 1.6)) {
        await render(unit.repeat(times))
        const drawn = container.querySelectorAll('*').length
        expect(drawn).toBeLessThan(1_510)
        if (!container.textContent?.includes('too many parts'))
          formatted = drawn
        if (formatted > 0) break
      }
      expect(formatted).toBeGreaterThan(20)
    },
    60_000,
  )

  it('keeps the colours of code while there is room, and always its text', async () => {
    const code = 'const total = [1, 2, 3].map((x) => x * 2)\n'
    const block = `\`\`\`js\n${code.repeat(20)}\`\`\`\n\n`
    await render(block.repeat(4))
    const blocks = [...container.querySelectorAll('pre')]
    expect(blocks).toHaveLength(4)
    for (const pre of blocks) expect(pre.textContent).toContain(code.trim())
    const pieces = blocks.map((pre) => pre.querySelectorAll('span').length)
    expect(pieces[0]).toBeGreaterThan(200)
    expect(pieces[3]).toBe(40)
  })

  it('says that HTML in the text is shown as it is written', async () => {
    const says = 'HTML in this text is shown as it is written.'
    for (const text of ['<div class="alert">\nx\n</div>', 'a<br>b']) {
      await render(text)
      expect(container.textContent).toBe(text + says)
    }
    for (const text of ['`<br>` a < b', '```html\n<br>\n```']) {
      await render(text)
      expect(container.textContent).not.toContain(says)
    }
  })

  it('formats no text that would hold up the page, and says so', async () => {
    for (const text of [
      '*a_ '.repeat(10_000),
      '['.repeat(2e4) + ']'.repeat(2e4),
    ]) {
      await render(text)
      expect(container.querySelector('pre')?.textContent).toBe(text)
      expect(container.textContent).toContain(
        'long, so it is shown as it is written',
      )
    }
  }, 60_000)

  it('shows text that breaks the parser as it is', async () => {
    const text = '>'.repeat(9000)
    await render(text)
    expect(container.querySelector('pre')?.textContent).toBe(text)
    expect(container.textContent).toContain('could not be formatted')
  })
})
