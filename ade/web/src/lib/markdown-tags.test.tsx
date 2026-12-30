import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { markdownTree } from './markdown'
import { rehypeTags } from './markdown-tags'

/** What a text draws, without the classes and the icons. */
const drawn = (source: string) =>
  renderToStaticMarkup(markdownTree(source, false))
    .replace(/<svg.*?<\/svg>/gs, '')
    .replace(/<\/?span[^>]*>/g, '')
    .replace(/ (class|data-slot|node)="[^"]*"/g, '')

describe('tags in a reply', () => {
  it.each([
    ['H<sub>2</sub>O and 10<sup>3</sup>', 'H<sub>2</sub>O and 10<sup>3</sup>'],
    ['Press <kbd>Esc</kbd>', 'Press <kbd>Esc</kbd>'],
    ['<b>one <i>two</i></b>', '<b>one <i>two</i></b>'],
    ['<b>**one** @x</b>', '<b><strong>one</strong> @x</b>'],
    ['one<br>two<BR/>three<br />four', 'one<br/>two<br/>three<br/>four'],
  ])('draws %j', (source, html) => {
    expect(drawn(source)).toBe(`<p>${html}</p>`)
  })

  it('breaks a line in a table cell', () => {
    expect(drawn('| a |\n| - |\n| one<br>two |')).toContain('one<br/>two')
  })

  it('folds a part, with its Markdown', () => {
    expect(
      drawn(
        '<details>\n<summary><b>Log</b></summary>\n\n- one\n\n</details>\n\nAfter',
      ),
    ).toMatch(
      /^<details>\s*<summary><b>Log<\/b><\/summary>\s*<ul>\s*<li>one<\/li>\s*<\/ul>\s*<\/details>\s*<p>After<\/p>$/,
    )
    expect(drawn('<details><summary>In one line</summary>Text</details>')).toBe(
      '<details><summary>In one line</summary>Text</details>',
    )
  })

  it('shows a fold that is not closed yet', () => {
    expect(drawn('<details>\n<summary>Log</summary>\n\nStill writing')).toMatch(
      /^<details open="">\s*<summary>Log<\/summary>\s*<p>Still writing<\/p><\/details>$/,
    )
  })
})

describe('a fold keeps what is written', () => {
  it('ends where a paragraph ends it', () => {
    expect(
      drawn(
        '<details><summary>Log</summary>\n\nlast line</details>\n\nConclusion',
      ),
    ).toMatch(
      /^<details><summary>Log<\/summary>\s*<p>last line<\/p><\/details>\s*<p>Conclusion<\/p>$/,
    )
    expect(
      drawn('<details><summary>Log</summary>\n\na <details>x</details>'),
    ).toContain('<p>a &lt;details&gt;x&lt;/details&gt;</p>')
  })

  it('ends in the middle of a paragraph, too', () => {
    const html = drawn(
      '<details><summary>Log</summary>\n\nline</details> after **that**\n\nConclusion',
    )
    expect(html).not.toContain('&lt;/details&gt;')
    const [fold, rest] = html.split('</details>')
    expect(fold).toContain('line')
    expect(rest).toContain('after <strong')
    expect(rest).toContain('Conclusion')
    // One that closes nothing leaves the paragraph whole.
    expect(drawn('line</details> after').match(/<p/g)).toHaveLength(1)
    expect(drawn('one <b>two</details> *three*</b>')).toBe(
      '<p>one <b>two&lt;/details&gt; <em>three</em></b></p>',
    )
  })

  it('is only one with a summary, or its end', () => {
    for (const source of [
      '<details> is the tag for folding.\n\nMore text',
      '- <details> folds\n- the next',
      'the end</details>\n\nMore text',
    ]) {
      expect(drawn(source)).not.toMatch(/<\/?details/)
      expect(drawn(source)).toMatch(/&lt;\/?details&gt;/)
    }
  })
})

describe('everything else stays the text it was', () => {
  it.each([
    'the <b> tag',
    'the </sup> tag',
    '<sup><b>x</sup>',
    'a <summary>x</summary> alone',
    'a <details>x</details> in a line',
    '<b onclick="x()">x',
    '<img src="https://example.com/x.png" onerror="x()">',
    '<script>x()</script>',
    '<iframe src="https://example.com"></iframe>',
    '<style>b { color: red }</style>',
    '<details ontoggle="x()" open>',
    '<sup/>x',
    '<img alt="<b>x</b>">',
    '<!-- <b>x</b> -->',
    '<pre>a<br>b</pre>',
  ])('%s', (source) => {
    const html = drawn(source)
    expect(html).not.toMatch(/<(?!\/?(p|sup)>)|onclick="|onerror="|ontoggle="/)
    const words = html
      .replace(/<[^>]*>/g, '')
      .replaceAll('&lt;', '<')
      .replaceAll('&gt;', '>')
      .replaceAll('&quot;', '"')
    expect(words).toBe(source === '<sup><b>x</sup>' ? '<b>x' : source)
  })

  it('in no time, however many', () => {
    const start = performance.now()
    for (const value of [
      '<b>'.repeat(50_000) + '</i>'.repeat(50_000),
      `<b>${'<br>'.repeat(200_000)}`,
      '<a "'.repeat(50_000),
    ]) {
      rehypeTags()({ type: 'root', children: [{ type: 'raw', value }] })
    }
    expect(performance.now() - start).toBeLessThan(3_000)
  })

  it('and code is never touched', () => {
    expect(drawn('`a<br>b`')).toContain('a&lt;br&gt;b')
  })
})
