import { expect, it } from 'vitest'
import { splitDocument } from '../document/parts'

const texts = (markdown: string, max?: number) => splitDocument(markdown, max).map((part) => (part.kind === 'text' ? part.text : 'TABLE'))

it('cuts between paragraphs, and leaves a short text whole', () => {
  expect(texts('# A\n\ntext')).toEqual(['# A\n\ntext'])
  expect(texts('')).toEqual([])
  const text = Array(50).fill('word '.repeat(40).trim()).join('\n\n')
  const parts = texts(text, 1000)
  expect(parts.every((part) => part.length <= 1000)).toBe(true)
  expect(parts.join('\n\n')).toBe(text)
})

it('makes a grid of a table that is too long to format, with every cell', () => {
  const rows = Array.from({ length: 400 }, (_, row) => `| ${row} | a \\| b | **bold** \`x|y\` |`)
  const [before, grid, after] = splitDocument(`Fruit\n\n| no | what \\*it\\* is |  |\n| --- | --- | --- |\n${rows.join('\n')}\n\nend`, 1000)
  expect([before, after]).toEqual([{ kind: 'text', text: 'Fruit' }, { kind: 'text', text: 'end' }])
  expect(grid).toMatchObject({ kind: 'table', table: { header: ['no', 'what *it* is', ''], columns: 3, moreRows: false } })
  expect(grid.kind === 'table' && [grid.table.rows.length, grid.table.rows[7]]).toEqual([400, ['7', 'a | b', 'bold x|y']])
})

it('puts no more cells into a part than the console draws', () => {
  const table = (rows: number) => `| a | b |\n| --- | --- |\n${'| 1 | 2 |\n'.repeat(rows)}`
  expect(splitDocument(table(250)).map((part) => part.kind)).toEqual(['table'])
  expect(texts(`${table(100)}\n${table(100)}\nend`)).toEqual([table(100).trim(), `${table(100).trim()}\n\nend`])
})

it('leaves every value under its column, whatever the backticks in a row', () => {
  const head = '| a | b | c | d |\n| --- | --- | --- | --- |'
  const rows = ['| don`t | 42 | won`t | 7 |', '| `x|y` | 1 | `z` | 2 |', '| \\`a | b\\` | 3 | \\| |', '| one | two |  |  |']
  const [grid] = splitDocument([head, ...rows].join('\n'))
  expect(grid.kind === 'table' && grid.table.rows).toEqual([['don`t', '42', 'won`t', '7'], ['x|y', '1', 'z', '2'], ['`a', 'b`', '3', '|'], ['one', 'two', '', '']])
  // Markdown itself keeps the first kind right, and would lose a value of the second.
  expect(splitDocument(`${head}\n${rows[0]}`)[0].kind).toBe('text')
  expect(splitDocument(`${head}\n${rows[1]}`)[0].kind).toBe('table')
})

it('reads code from left to right, as Markdown does', () => {
  const rows = [
    [['`|`', '`x | y`'], ['|', 'x | y']],
    [['`a||b`', '`||`'], ['a||b', '||']],
    [['`on|off`', '`off`'], ['on|off', 'off']],
    [['`mode`', '`on|off`'], ['mode', 'on|off']],
    [['`x|y`', 'it`s'], ['x|y', 'it`s']],
    [['`[a|b]`', '`c` and `d`'], ['[a|b]', 'c and d']],
    [['it`s', '`a|b`'], ['it`s', 'a|b']],
    [['`` `|` ``', '`c`'], ['`|`', 'c']],
  ]
  for (const [cells, values] of rows) {
    const [grid] = splitDocument(`| a | b |\n| --- | --- |\n| ${cells.join(' | ')} |`)
    expect(grid.kind === 'table' && grid.table.rows, cells.join()).toEqual([values])
  }
  const [grid] = splitDocument('| a | b | c | d |\n| --- | --- | --- | --- |\n| don`t | 42 | won`t | `a|b` |')
  expect(grid.kind === 'table' && grid.table.rows).toEqual([['don`t', '42', 'won`t', 'a|b']])
})

it('shows a table as it was read when a row fits its header in two ways', () => {
  for (const cells of [['don`t', 'see (`a|b`)'], ['The user`s shell', 'Use:`ls|wc` to count'], ['a`b', 'c`d|e`f']]) {
    const table = `| a | b |\n| --- | --- |\n| ${cells.join(' | ')} |`
    const [part] = texts(table)
    expect(part, cells.join()).toContain('could not be told apart for certain')
    expect(part).toContain(table)
  }
})

it('never puts a value under another column without a word', () => {
  // Rows as the converter writes them. Only the last backtick of a text can be
  // bare, and none before code; code is not escaped, and has a longer fence
  // around its own backticks.
  let seed = 7
  const pick = <T,>(from: T[]) => from[(seed = (seed * 48271) % 2147483647) % from.length]
  const written = (text: string, beforeCode: boolean) => {
    const last = beforeCode ? text.length : text.lastIndexOf('`')
    return [...text].map((char, at) => (char === '|' || (char === '`' && at < last) ? `\\${char}` : char)).join('')
  }
  const code = (text: string) => (text.includes('`') ? `\`\` ${text} \`\`` : `\`${text}\``)
  const words = ['don`t', 'plain', 'see (', ')', 'a|b', 'it`s x`y', '42', 'or', '`', 'x:']
  const codes = ['a|b', 'off', '|', 'x | y', 'a||b', '`|`', 'ls | wc']
  let grids = 0
  for (let row = 0; row < 20_000; row++) {
    const columns = pick([2, 3, 4])
    const cells = Array.from({ length: columns }, () => {
      const kinds = pick([['text'], ['text'], ['code'], ['text', 'code'], ['code', 'text'], ['text', 'code', 'text']])
      const parts = kinds.map((kind) => ({ kind, text: pick(kind === 'code' ? codes : words) }))
      // Right after code a bare backtick would run into its end, for Markdown too.
      const gap = parts.some(({ text }) => text.startsWith('`')) ? ' ' : pick(['', ' '])
      return { source: parts.map(({ kind, text }, at) => (kind === 'code' ? code(text) : written(text, at + 1 < parts.length))).join(gap), value: parts.map(({ text }) => text).join(gap) }
    })
    const line = `|${' --- |'.repeat(columns)}`
    const [part] = splitDocument(`|${' a |'.repeat(columns)}\n${line}\n| ${cells.map(({ source }) => source).join(' | ')} |`)
    if (part.kind !== 'table') continue
    grids++
    // Backticks of a cell may pair in another way, its place may not change.
    const plain = (value: string) => value.replaceAll('`', '').replaceAll(' ', '')
    expect(part.table.rows[0].map(plain), cells.map(({ source }) => source).join(' | ')).toEqual(cells.map(({ value }) => plain(value)))
  }
  expect(grids).toBeGreaterThan(10_000)
}, 60_000)

it('shows a table as it was read when a row does not fit its header', () => {
  const table = '| a | b | c |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n| a`x | y`b | `p|q` |'
  const parts = texts(`before\n\n${table}\n\nafter`)
  expect(parts).toHaveLength(3)
  expect(parts[1]).toContain('could not be told apart for certain')
  expect(parts[1]).toContain(`\n${table}\n`)
  const long = texts(`${table}\n${'| 4 | 5 | 6 |\n'.repeat(100)}`, 500)
  expect(long.length).toBeGreaterThan(2)
  expect(long.join('\n').match(/\| 4 \| 5 \| 6 \|/g)).toHaveLength(100)
  for (const part of long) expect(part).toMatch(/(?:^|\n)(~+)\n[^]*\n\1$/)
})

it('comes to an end whatever a row is made of, and in few parts', () => {
  for (const ticks of [1998, 2000, 20_000]) {
    for (const cell of ['\\|', '\u{1f34e}', 'x']) {
      const row = `| a${'`'.repeat(ticks)}x | y${'`'.repeat(ticks)}b | \`p|q\` ${cell} |`
      const parts = texts(`| a | b | c |\n| --- | --- | --- |\n${row}`)
      expect(parts.length).toBeLessThan(20)
      expect(parts.join('').length).toBeLessThan(2 * row.length + 1000)
    }
  }
  for (const max of [1, 2, 3]) expect(texts('\\|\u{1f34e}\\\\ a'.repeat(20), max).join('').replaceAll(' ', '')).toBe('\\|\u{1f34e}\\\\a'.repeat(20))
})

it('says what a cell says, also where it writes HTML', () => {
  const [grid] = splitDocument(`| a |\n| --- |\n${'| Don&amp;#39;t &amp;copy; R&D `&amp;` |\n'.repeat(500)}`)
  expect(grid.kind === 'table' && grid.table.rows[0]).toEqual(['Don&#39;t &copy; R&D &amp;'])
})

it('cuts a long paragraph between words, and leaves characters whole', () => {
  const words = 'one two - three '.repeat(100).trim()
  const cut = texts(words, 300)
  expect(cut.join(' ')).toBe(words)
  for (const part of cut) expect(part).toMatch(/^[a-z]/)
  const apples = '\u{1f34e}'.repeat(200)
  expect(texts(apples, 101).join('')).toBe(apples)
  for (const part of texts(apples, 101)) expect([...part].every((char) => char === '\u{1f34e}')).toBe(true)
})

it('goes on after a code block that begins a list item', () => {
  const parts = texts(`- \`\`\`\n  a\n\n  b\n  \`\`\`\n\n${'word '.repeat(30).trim()}\n\nend`, 100)
  expect(parts[0]).toBe('- ```\n  a\n\n  b\n  ```')
  expect(parts.at(-1)).toContain('end')
  expect(parts.length).toBeGreaterThan(2)
})

it('keeps sixty long questions in one table', () => {
  const head = `| ${Array.from({ length: 60 }, (_, at) => `Question ${at} ${'why '.repeat(35)}`).join(' | ')} |\n|${' --- |'.repeat(60)}`
  const parts = splitDocument(`${head}\n${`|${' 5 |'.repeat(60)}\n`.repeat(300)}`)
  expect(parts).toHaveLength(1)
  expect(parts[0].kind === 'table' && [parts[0].table.columns, parts[0].table.rows.length]).toEqual([60, 300])
})

it('keeps a fence whole, and cuts a line without end', () => {
  const fence = `\`\`\`\n${'a\n\n'.repeat(100)}\`\`\``
  expect(texts(`x\n\n${fence}\n\ny`, 100)).toEqual(['x', fence, 'y'])
  expect(texts('x'.repeat(250), 100).map((part) => part.length)).toEqual([100, 100, 50])
})

it('makes no code of a list that is cut', () => {
  const list = Array.from({ length: 60 }, (_, at) => `- item ${at}\n  - sub ${at}\n    - deep ${at}\n\n      more ${at}`).join('\n\n')
  for (const part of texts(list, 300)) expect(part.split('\n')[0]).toMatch(/^\S/)
})

it('is quick with hostile text, also when it almost matches', () => {
  const start = performance.now()
  for (const piece of ['|', '-', '|-', '\n', '```\n', ' ', '| a\n', '~', ' --- |', '| --- ']) splitDocument(piece.repeat(100_000 / piece.length))
  for (const row of ['-'.repeat(99_000), '| --- |'.repeat(14_000), `|${' --- |'.repeat(16_000)}`]) splitDocument(`| a | b |\n${row}x\nc`)
  splitDocument(`a|b\n${'-'.repeat(99_000)}x\nc`)
  for (const row of ['`|'.repeat(50_000), '|``'.repeat(33_000), Array.from({ length: 440 }, (_, n) => `|${'`'.repeat(n)}`).join('')]) splitDocument(`| a |\n| --- |\n|${row}|`)
  expect(performance.now() - start).toBeLessThan(2000)
})
