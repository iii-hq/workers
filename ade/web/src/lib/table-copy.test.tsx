// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { FileNavigationContext } from '@/lib/file-navigation'
import { Markdown } from '@/lib/markdown'
import { setMentionRuntime } from '@/lib/mentions/runtime'
import {
  tableToChatText,
  tableToCsv,
  tableToHtml,
  tableToMarkdown,
} from '@/lib/table-copy'

let container: HTMLDivElement
let root: Root
const openFile = vi.fn()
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
  await act(async () => root.unmount())
  container.remove()
  openFile.mockReset()
  vi.unstubAllGlobals()
})

/** The table as a chat shows it, or a page with no files to open. */
async function render(markdown: string, inChat = true) {
  await act(async () =>
    root.render(
      <FileNavigationContext.Provider value={inChat ? openFile : undefined}>
        <Markdown>{markdown}</Markdown>
      </FileNavigationContext.Provider>,
    ),
  )
  const table = container.querySelector('table')
  if (!table) throw new Error('no table')
  return table
}

const oneCell = (cell: string) => `| Cell |\n| --- |\n| ${cell} |`
const cellOf = (table: HTMLTableElement) => table.rows[1].cells[0]
const csvOf = async (cell: string, inChat?: boolean) =>
  tableToCsv(await render(oneCell(cell), inChat)).slice('Cell\n'.length)
const markdownOf = async (cell: string, inChat?: boolean) =>
  tableToMarkdown(await render(oneCell(cell), inChat))
    .split('\n')[2]
    .slice(2, -2)

describe('a table as Markdown', () => {
  it.each([
    // T3 Code's cases: prose, links and code that must not change on the way.
    'a\\*word\\*b and a_word_b; \\~\\~literal\\~\\~',
    '\\- cell',
    '\\[x\\](y) and \\`code\\` and \\<b> and \\&amp;',
    'see C:\\\\me\\\\.t3\\\\shot.png',
    '**bold** and *slanted* and ~~struck~~ and ***both***',
    'red\\|blue',
    '`red\\|blue`',
    '`red\\\\|blue`',
    '`red\\\\\\|blue`',
    '`` a`b `` and `` ` ``',
    '` a ` and `a  b`',
    '<ops@example.com>+<admin@example.com>',
    '<ops@example.com><admin@example.com>',
    '<ops@example.com> + <admin@example.com>',
    '<admin@example.com>.team',
    '[https://example.com/api/](https://example.com/api/)?view=full',
    '[https://example.com/](https://example.com/)[docs](https://example.com/docs)',
    '[https://example.com/](https://example.com/)**(beta)**',
    '**https://example.com/**',
    'CORS allows [https://example.com/api/](https://example.com/api/)\\* only',
    '[https://example.com/api/](https://example.com/api/)获取文档',
    '[array\\[index\\]](https://example.com)',
    '[C:\\\\work\\\\\\[id\\]\\\\page.tsx](https://example.com)',
    '[a \\| b](https://example.com/?a=1&copy=2\\|3)',
    '[Setup](#setup)',
    'wow\\![docs](https://example.com)',
    '![build](/ci.svg)![coverage](/cov.svg)',
    '[![build \\[ok\\]](/ci.svg)](https://example.com/ci)',
    // iii's own: chips, pills and the literal tags it shows.
    '`src/app.ts` and [the app](src/app.ts:12)',
    '[`src/app.ts`](src/app.ts)',
    '`iii://storage/a/b.png` and [picture](iii://storage/a/b.png)',
    '`https://example.com/a`',
    'write `<br>` for a break',
    '@fn(shell::exec) then #file(src/a.ts:3-9) and /skill:review',
    '@kanban(id="card-1") is open',
    '![shot](https://stranger.example/a.png)',
    '~5 min to ~10 min',
    '~struck~ and \\~not\\~',
    'one<br>two<br/>three',
    '',
  ])('reads back the same: %s', async (cell) => {
    const table = await render(oneCell(cell))
    const before = cellOf(table).innerHTML
    // `<br/>` is copied as `<br>`: the same break in another spelling.
    const shown = (html: string) => html.replaceAll('&lt;br/&gt;', '&lt;br&gt;')

    expect(shown(cellOf(await render(tableToMarkdown(table))).innerHTML)).toBe(
      shown(before),
    )
  })

  it.each([
    ['https://example.com/a, then more', 'https://example.com/a, then more'],
    ['mail ops@example.com', 'mail ops@example.com'],
    ['see https://de.example.org/Straße', 'see https://de.example.org/Straße'],
    ['~5 min', '~5 min'],
    ['5 \\* 3', '5 * 3'],
    ['snake_case_name', 'snake_case_name'],
    ['`src/app.ts`', '`src/app.ts`'],
    ['`https://example.com/a`', '`https://example.com/a`'],
    ['[the app](/repo/src/app.ts:12)', '[the app](/repo/src/app.ts:12)'],
    ['one<br />two', 'one<br>two'],
    ['#file(/repo/deep/src/a.ts:3)', '#file(/repo/deep/src/a.ts:3)'],
    ['a\\|b', 'a\\|b'],
  ])('is written the way a person would: %s', async (cell, expected) => {
    expect(await markdownOf(cell)).toBe(expected)
  })

  it('keeps links to files where no chat can open them', async () => {
    expect(await markdownOf('[the app](src/app.ts)', false)).toBe(
      '[the app](src/app.ts)',
    )
  })

  it('keeps the alignment of each column and empty cells in place', async () => {
    const markdown = [
      '| L | C | R | none |',
      '| :--- | :---: | ---: | --- |',
      '| a |  | c |  |',
      '| short |  |  |  |',
    ].join('\n')
    const table = await render(
      markdown.replace('| short |  |  |  |', '| short'),
    )
    expect(tableToMarkdown(table)).toBe(markdown)
  })

  it.each([
    ['why', 'why'],
    // Footnotes ignore case, and to the parser "ß" is a small "SS".
    ['Größe', 'grösse'],
    ['100%', '100%'],
  ])('names the footnote %s the way the reply does', async (name, shown) => {
    const table = await render(
      `${oneCell(`12[^${name}]`)}\n\n[^${name}]: Because.`,
    )
    expect(tableToMarkdown(table)).toContain(`| 12[^${shown}] |`)
    expect(tableToCsv(table)).toBe(`Cell\n12[${shown}]`)
  })
})

describe('a table as CSV', () => {
  it('quotes commas and quotes and keeps a space at a line break', async () => {
    const table = await render(
      '| a, b | "said" |\n| --- | --- |\n| one<br>two | plain |',
    )
    expect(tableToCsv(table)).toBe('"a, b","""said"""\none two,plain')
  })

  it('keeps the spaces of inline code and folds those of prose', async () => {
    expect(await csvOf('`"a  b"`')).toBe('"""a  b"""')
    expect(await csvOf('`  a  `')).toBe('" a "')
    expect(await csvOf('&nbsp;')).toBe('')
    expect(await csvOf('&nbsp;a &nbsp; b&nbsp;')).toBe('a b')
  })

  it.each([
    ['=1+1', "'=1+1"],
    [
      '`=HYPERLINK("https://x.example","y")`',
      `"'=HYPERLINK(""https://x.example"",""y"")"`,
    ],
    ['@SUM(1)', "'@SUM(1)"],
    ['+1+cmd', "'+1+cmd"],
    ["-2+3+cmd\\|' /C calc'!A0", "'-2+3+cmd|' /C calc'!A0"],
    ['\\- note', "'- note"],
    ['&#9;=1+1', "'=1+1"],
    ['`\t=1+1`', "'    =1+1"],
  ])('leaves no formula behind: %s', async (cell, expected) => {
    expect(await csvOf(cell)).toBe(expected)
  })

  it.each([
    ['a; =1+1', `"a;' =1+1"`],
    ['x;\\-2+3+cmd', `"x;'-2+3+cmd"`],
    ['x;"=1+1"', `"x;'""=1+1"""`],
    ['1;-5;+3 %', '"1;-5;+3 %"'],
    ['a;b', '"a;b"'],
  ])('is safe where ";" begins a new cell: %s', async (cell, expected) => {
    expect(await csvOf(cell)).toBe(expected)
  })

  it.each([
    '-5',
    '-1200.50',
    '+3',
    '-12%',
    '-$5',
    '-4 ms',
    '-1.5e-3',
    '-',
    '-.5',
  ])('leaves a signed value alone: %s', async (cell) => {
    expect(await csvOf(cell.replace(/^-$/, '\\-'))).toBe(cell)
  })

  it('says what a chip shows, without its glyph or its messages', async () => {
    expect(await csvOf('@fn(shell::exec)')).toBe('shell::exec')
    expect(await csvOf('#file(/repo/deep/src/a.ts:3)')).toBe(
      '/repo/deep/src/a.ts:3',
    )
    expect(await csvOf('/skill:review it')).toBe('/review it')
    expect(await csvOf('`src/app.ts` and [the app](src/app.ts)')).toBe(
      'src/app.ts and the app',
    )
    // No name yet, so the mention itself instead of a cut id.
    expect(await csvOf('@kanban(id="1234567890abc")')).toBe(
      `"'@kanban(id=""1234567890abc"")"`,
    )
  })

  it('names a mention the way its pill does', async () => {
    setMentionRuntime({
      listProviders: async () => [
        {
          v: 1,
          name: 'kanban',
          label: 'Tickets',
          search: 'kanban::mention::search',
          getFunctionId: 'kanban::mention::get',
        },
      ],
      search: pending,
      get: async (_provider, id) => ({ id, label: 'Fix login', hint: 'KAN-7' }),
    })
    const table = await render(oneCell('@kanban(id="card-1") is open'))
    await vi.waitFor(() => expect(table.textContent).toContain('Fix login'))
    expect(tableToCsv(table)).toBe('Cell\nKAN-7 Fix login is open')
    expect(tableToMarkdown(table)).toContain('| @kanban(id="card-1") is open |')
  })

  it('keeps a tag named in code', async () => {
    expect(await csvOf('write `<br>` for a break')).toBe(
      'write <br> for a break',
    )
  })

  it('names pictures, a held one without its host and its button', async () => {
    expect(await csvOf('![Sales](https://stranger.example/a.png)')).toBe(
      'Sales',
    )
    expect(await csvOf('![](https://stranger.example/a.png)')).toBe('a.png')
    expect(await csvOf('![build](/ci.svg)![coverage](/cov.svg)')).toBe(
      'build coverage',
    )
  })

  it('leaves out what a click on a file had to say', async () => {
    openFile.mockRejectedValue(new Error('The IDE is not installed.'))
    const table = await render(oneCell('[the app](src/app.ts)'))
    await act(async () => table.querySelector('button')?.click())
    expect(table.textContent).toContain('The IDE is not installed.')
    expect(tableToCsv(table)).toBe('Cell\nthe app')
    expect(tableToMarkdown(table)).toContain('| [the app](src/app.ts) |')
  })
})

describe('a table as HTML', () => {
  it('escapes text and keeps alignment, line breaks and code spaces', async () => {
    const table = await render(
      [
        '| Name | Amount |',
        '| --- | ---: |',
        '| A & B \\<"Ltd"> | 1,200 |',
        '| one<br>two | `a  b c` |',
      ].join('\n'),
    )
    const structure = tableToHtml(table).replace(
      / style="([^"]*)"/g,
      (_, style: string) => {
        const align = /text-align:(\w+)/.exec(style)?.[1]
        return align ? ` align="${align}"` : ''
      },
    )
    expect(structure).toBe(
      [
        '<table>',
        '  <thead>',
        '    <tr><th align="left">Name</th><th align="right">Amount</th></tr>',
        '  </thead>',
        '  <tbody>',
        '    <tr><td>A &amp; B &lt;&quot;Ltd&quot;&gt;</td><td align="right">1,200</td></tr>',
        '    <tr><td>one<br>two</td><td align="right"><code>a\u00a0 b c</code></td></tr>',
        '  </tbody>',
        '</table>',
      ].join('\n'),
    )
  })
})

describe('the cells of a table as HTML', () => {
  it.each([
    [
      '[docs](https://example.com/?a=1&b=2) and **bold *both***',
      '<a href="https://example.com/?a=1&amp;b=2">docs</a> and <strong>bold <em>both</em></strong>',
    ],
    ['`<b>` in [the app](src/app.ts)', '<code>&lt;b&gt;</code> in the app'],
    ['@fn(shell::exec)', 'shell::exec'],
    [
      '[![build](/a.svg)](https://a.example)![coverage](/b.svg)',
      '<a href="https://a.example">build</a> coverage',
    ],
    // Not loaded by the person, so not by what it is pasted into either.
    ['![Sales](https://stranger.example/a.png)', 'Sales'],
  ])('keep what the reply says: %s', async (cell, html) => {
    const copied = tableToHtml(await render(oneCell(cell)))
    expect(/<td [^>]*>(.*)<\/td>/.exec(copied)?.[1]).toBe(html)
  })
})

describe('a table for chat apps', () => {
  it('lines columns up inside a fence longer than any in it', async () => {
    const table = await render(
      [
        '| Name | Amount |',
        '| --- | ---: |',
        '| Ada | 1,200 |',
        '| 東京 | 5 |',
        '| Acme™ | 7 |',
        '| \\`\\`\\` | |',
      ].join('\n'),
    )
    const aligned = [
      'Name   Amount',
      '-----  ------',
      'Ada     1,200',
      '東京        5',
      'Acme™       7',
      '```',
    ].join('\n')
    const { text, html } = tableToChatText(table)
    expect(text).toBe(`\`\`\`\`\n${aligned}\n\`\`\`\``)
    expect(html).toBe(`<pre>${aligned}</pre>`)
  })
})
