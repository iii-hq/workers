import { describe, expect, it } from 'vitest'
import { prepareText } from '../document/text'

describe('what the converter writes', () => {
  it('has its notes as a list at the end, and every mark leads to one', () => {
    const out = prepareText('Claim.[^1] More.[^2]\n\n[^1]: First note.\n\n    With a second paragraph.\n\n[^2]: Second note.\n', 1000)
    expect(out).toEqual({
      body: 'Claim.\\[1\\] More.\\[2\\]',
      notes: '\\[1\\] First note.\n\nWith a second paragraph.\n\n\\[2\\] Second note.',
      cut: false,
      notesMissing: false,
    })
    expect(prepareText('Text\n\n[^1]: Kept.\n', 1000).notes).toBe('\\[1\\] Kept.')
  })

  it('keeps the notes of the part that is shown, and says when some are gone', () => {
    const long = `Claim[^1] here.\n\n${'word '.repeat(300)}[^2]\n\n[^1]: The source.\n\n[^2]: Later.\n`
    const cut = prepareText(long, 100)
    expect(cut).toMatchObject({ cut: true, notes: '\\[1\\] The source.', notesMissing: false })
    expect(cut.body.length).toBeLessThanOrEqual(110)
    expect(prepareText('Claim[^7] here.', 100)).toMatchObject({ body: 'Claim\\[7\\] here.', notesMissing: true })
  })

  it('cuts a line that is longer than all that is shown, and never drops it', () => {
    for (const title of ['', '# A talk\n\n']) {
      const out = prepareText(`${title}${'So we said it again. '.repeat(6000)}\n\nend`, 100_000)
      expect(out.cut).toBe(true)
      expect(out.body.length).toBeGreaterThan(99_000)
      expect(out.body.length).toBeLessThanOrEqual(100_000)
      expect(out.body).toMatch(/(?:So|we|said|it|again\.)$/)
    }
    // Between words when there are some, never inside a character or an escape.
    expect(prepareText('\u{1f34e}'.repeat(100), 51).body).toBe('\u{1f34e}'.repeat(25))
    expect(prepareText('\\*'.repeat(100), 51).body).toBe('\\*'.repeat(25))
    expect(prepareText(`\`\`\`\n${'x'.repeat(200)}\n\`\`\``, 100).body.length).toBeGreaterThan(90)
    // Half a row would leave its last values out.
    expect(prepareText(`| a |\n| --- |\n| ${'b'.repeat(200)} |`, 100).body).toBe('| a |\n| --- |')
  })

  it('shows the first columns of a table whose header alone is too long', () => {
    const questions = Array.from({ length: 400 }, (_, at) => `Question ${at} \\| ${'why '.repeat(70).trim()}`)
    const table = `| ${questions.join(' | ')} |\n|${' --- |'.repeat(400)}\n|${' 5 |'.repeat(400)}`
    for (const title of ['', '# Survey\n\n']) {
      const { body, cut } = prepareText(title + table, 100_000)
      expect(cut).toBe(true)
      expect(body.length).toBeLessThanOrEqual(100_000)
      const [header, line] = body.slice(title.length).split('\n')
      expect(header.startsWith(`| ${questions[0]} | ${questions[1]} |`)).toBe(true)
      expect(header.endsWith(' |')).toBe(true)
      const columns = line.split(' --- ').length - 1
      expect(columns).toBeGreaterThan(300)
      expect(header).toBe(`| ${questions.slice(0, columns).join(' | ')} |`)
    }
    expect(prepareText(`| ${'a'.repeat(500)} | b |\n| --- | --- |`, 100).body).toBe('a'.repeat(98))
  })

  it('takes the last definition of a note, and leaves a paragraph that looks like one', () => {
    const out = prepareText('Sales[^1]\n\n[^1]: values in euro\n\nMore text.\n\n[^1]: The real note.\n', 1000)
    expect(out).toMatchObject({ body: 'Sales\\[1\\]\n\n\\[1\\]: values in euro\n\nMore text.', notes: '\\[1\\] The real note.', notesMissing: false })
    const last = prepareText('Sales[^1] and more[^2]\n\n[^2]: values in euro\n\n[^1]: One.\n\n[^2]: Two.\n', 1000)
    expect(last).toMatchObject({ body: 'Sales\\[1\\] and more\\[2\\]\n\n\\[2\\]: values in euro', notes: '\\[1\\] One.\n\n\\[2\\] Two.' })
  })

  it('keeps code in a cell as it is, also with a `|` in it', () => {
    const row = '| `<a id="a"></a>|x` | <a id="b"></a>y |'
    expect(prepareText(row, 1000).body).toBe('| `<a id="a"></a>|x` | y |')
  })

  it('shows nothing more once a line has taken all the room', () => {
    for (const next of ['y'.repeat(200), `- ${'y'.repeat(200)}`]) {
      expect(prepareText(`${'x'.repeat(100)}\n${next}`, 100)).toMatchObject({ body: 'x'.repeat(100), cut: true })
    }
  })

  it('sees its own marks between the stray backticks of two cells', () => {
    expect(prepareText('| don`t | a<br>b[^1] | won`t |\n\n[^1]: Note', 1000)).toMatchObject({ body: '| don`t | a b\\[1\\] | won`t |', notesMissing: false })
  })

  it('takes the breaks and anchors of its own HTML out, and nothing the person wrote', () => {
    const own = '<a id="my-mark"></a>Target\n\n|  |  |\n| --- | --- |\n| one<br>two<br>• three | x |'
    expect(prepareText(own, 1000).body).toBe('Target\n\n|  |  |\n| --- | --- |\n| one two • three | x |')
    // As the converter escapes it in a text.
    const written = 'a \\<br> b \\[^1] c \\\\<br>'
    expect(prepareText(written, 1000).body).toBe('a \\<br> b \\[^1] c \\\\ ')
  })

  it('leaves code untouched, in a line, a fence and a list', () => {
    for (const code of ['`<br>` and ``a`<br>[^1]``', '```html\n<br>[^1]\n\n[^1]: x\n```', '- a\n\n  ```\n  <br>\n  ```', '- ```\n  <br>\n  ```', '> ````\n> ```\n> <br>\n> ````']) {
      expect(prepareText(code, 1000).body).toBe(code)
    }
    expect(prepareText('```\n<br>\n```\n<br>', 1000).body).toBe('```\n<br>\n```\n ')
  })

  it('is quick with hostile text', () => {
    const start = performance.now()
    const runs = Array.from({ length: 1400 }, (_, n) => `a${'`'.repeat(n + 1)}`).join('')
    for (const text of [runs, ...['`', '\\', '<a id="', '<br', '[^', '[^1]: ', '[^1]: a\n\n', '``` ', '> ', '```\n', '\n'].map((piece) => piece.repeat(1_000_000 / piece.length))]) prepareText(text, 100_000)
    expect(performance.now() - start).toBeLessThan(5000)
  }, 20_000)
})
