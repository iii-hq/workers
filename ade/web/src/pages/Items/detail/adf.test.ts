import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'
import { drawTree } from '@/lib/markdown'
import { adfTree } from './adf'
import { adfText } from './readable-markdown'

const text = (words: string, ...marks: string[]) => ({
  type: 'text',
  text: words,
  marks: marks.map((type) => ({ type })),
})
const paragraph = (...content: object[]) => ({ type: 'paragraph', content })
const list = (type: string, ...all: object[][]) => ({
  type,
  content: all.map((content) => ({ type: 'listItem', content })),
})
const task = (state: string, words: string) => ({
  type: 'taskItem',
  attrs: { state },
  content: [text(words)],
})
const row = (type: string, ...all: (string | object)[]) => ({
  type: 'tableRow',
  content: all.map((one) =>
    typeof one === 'string' ? { type, content: [paragraph(text(one))] } : one,
  ),
})
const link = (href: string) => ({ type: 'link', attrs: { href } })
/** As it is drawn, without the looks the console gives each tag. */
const drawn = (...content: object[]) => {
  const tree = adfTree(JSON.stringify({ type: 'doc', version: 1, content }))
  return renderToStaticMarkup(drawTree(tree ?? {})).replace(
    /<(\/?\w+)([^>]*)>/g,
    (_, tag, more) => `<${tag}${/ href="[^"]*"/.exec(more)?.[0] ?? ''}>`,
  )
}
/** Only what a person reads. */
const read = (html: string) =>
  html
    .replace(/<[^>]*>/g, '')
    .replaceAll('&lt;', '<')
    .replaceAll('&gt;', '>')
    .replaceAll('&quot;', '"')
    .replaceAll('&#x27;', "'")
    .replaceAll('&amp;', '&')

it('draws words, their looks and links', () => {
  const html = drawn(
    { type: 'heading', attrs: { level: 2 }, content: [text('The plan')] },
    paragraph(
      text('It is '),
      text('ready ', 'strong'),
      text('now', 'strong', 'em'),
      { type: 'hardBreak' },
      { ...text('here'), marks: [link('https://quay.example/a')] },
      text(' a`b', 'code'),
      { type: 'hardBreak' },
    ),
  )
  expect(html).toContain('<h2>The plan</h2>')
  expect(html).toContain('<strong>ready </strong><em><strong>now')
  expect(html.match(/<br/g)).toHaveLength(1)
  expect(html).toContain('href="https://quay.example/a"')
  expect(read(html)).toContain('a`b')
  // Never a link that runs something.
  const bad = { ...text('press'), marks: [link('javascript:alert(1)')] }
  expect(drawn(paragraph(bad))).toBe('<p>press</p>')
})

it.each([
  '1. *a* _b_ [c](d) <b>e</b> `f` # g | h ~~i~~ &amp; \\',
  '# no heading',
  '    no code',
  '- no list',
  '=====',
  'Look![no](picture)',
])('leaves words alone that look like Markdown or HTML: %s', (words) => {
  const html = drawn(paragraph(text(words)))
  expect(read(html)).toBe(words)
  expect(html).toMatch(/^<p>[^<]*<\/p>$/)
})

it('keeps lists in lists, tasks in tasks, and code', () => {
  const inner = {
    ...list('orderedList', [paragraph(text('Inner'))]),
    attrs: { order: 3 },
  }
  expect(drawn(list('bulletList', [paragraph(text('Outer')), inner]))).toMatch(
    /<ul>\s*<li>Outer\s*<ol>\s*<li>Inner<\/li>/,
  )
  const more = { type: 'taskList', content: [task('TODO', 'b')] }
  const html = drawn({
    type: 'taskList',
    content: [task('DONE', 'a'), more, task('TODO', 'c')],
  })
  expect(html.match(/<input/g)).toHaveLength(3)
  expect(html).toMatch(/a\s*<ul>[\s\S]*b[\s\S]*<\/ul>[\s\S]*c/)
  const code = { type: 'codeBlock', attrs: { language: 'ts' } }
  expect(read(drawn({ ...code, content: [text('```\n<b>')] }))).toContain(
    '```\n<b>',
  )
})

it('draws a table, also one without a head or with cells over several', () => {
  const cells = (...rows: object[]) =>
    drawn({ type: 'table', content: rows })
      .match(/<(?:tr|t[hd])>|<\/tr>|(?<=<span>)[^<]*/g)
      ?.join('')
      .replace(/<tr>/g, '')
      .split('</tr>')
      .map((one) => one.split(/<t[hd]>/).slice(1))
      .slice(0, -1)
  const head = row('tableHeader', 'a', 'b')
  expect(cells(head, row('tableCell', 'x|y', '2'))).toEqual([
    ['a', 'b'],
    ['x|y', '2'],
  ])
  expect(cells(row('tableCell', '1', '2'))).toEqual([
    ['', ''],
    ['1', '2'],
  ])
  const high = {
    type: 'tableCell',
    attrs: { rowspan: 2 },
    content: [paragraph(text('both'))],
  }
  expect(
    cells(head, row('tableCell', high, '1'), row('tableCell', '2')),
  ).toEqual([
    ['a', 'b'],
    ['both', '1'],
    ['', '2'],
  ])
})

it('says who and what is named, and that there is a file', () => {
  const html = drawn(
    paragraph(
      { type: 'mention', attrs: { id: '1', text: '@Mira' } },
      text(' '),
      { type: 'date', attrs: { timestamp: '1766793600000' } },
      text(' '),
      { type: 'status', attrs: { text: 'LATE ' } },
      text(' '),
      { type: 'emoji', attrs: { shortName: ':ok:', text: '👌' } },
    ),
    {
      type: 'mediaSingle',
      content: [{ type: 'media', attrs: { id: 'x', alt: 'plan.png' } }],
    },
    { type: 'panel', content: [paragraph(text('Mind this'))] },
  )
  expect(read(html)).toContain('@Mira 2025-12-27 LATE 👌')
  expect(read(html)).toContain('(plan.png, on the service)')
  expect(html).toMatch(/<blockquote>\s*<p>Mind this/)
})

it('keeps the words of what it doesn’t know, and takes only documents', () => {
  const odd = { type: 'layoutSection', content: [paragraph(text('Still'))] }
  const html = drawn(odd, { type: 'new', content: [text('here')] })
  expect(html).toMatch(/<p>Still<\/p>\s*<p>here<\/p>/)
  expect(adfTree('not JSON')).toBeNull()
  expect(adfTree('{"type":"paragraph"}')).toBeNull()
})

it('doesn’t stand still over lists that are absurdly deep', () => {
  let deep: object = paragraph(text('Bottom'))
  for (let at = 0; at < 1_000; at += 1) deep = list('bulletList', [deep])
  const html = drawn(deep)
  expect(html).toContain('Bottom')
  expect(html.match(/<ul/g)?.length).toBeLessThan(30)
})

it('draws what is broken as far as it goes, and never throws', () => {
  const code = [{ type: 'code' }]
  expect(drawn(paragraph({ type: 'text', text: null, marks: code }))).toBe(
    '<p><code></code></p>',
  )
  expect(read(drawn(paragraph({ type: 'text', text: 5, marks: 'x' })))).toBe(
    '5',
  )
  expect(
    read(drawn(null as never, paragraph(null as never, text('Here')))),
  ).toBe('Here')
  const marks = Array.from({ length: 3_000 }, () => ({ type: 'strong' }))
  expect(drawn(paragraph({ ...text('Loud'), marks }))).toBe(
    '<p><strong>Loud</strong></p>',
  )
  const doc = { type: 'doc', content: [null, paragraph(text('Here'))] }
  expect(adfText(JSON.stringify(doc))).toBe('Here')
})

it('fills a table only so far, and keeps its words', () => {
  const cell = (words: string) => ({
    type: 'tableCell',
    attrs: { colspan: 50, rowspan: 9_999 },
    content: [paragraph(text(words))],
  })
  const wide = Array.from({ length: 50 }, (_, at) => cell(`w${at}`))
  const rows = Array.from({ length: 300 }, () => row('tableCell'))
  const table = { type: 'table', content: [row('tableCell', ...wide), ...rows] }
  const html = drawn(table, table)
  expect(html.match(/<t[hd]>/g)?.length).toBeLessThan(6_000)
  expect(html).toContain('w49')
})

it('keeps the paragraphs of one point apart', () => {
  const two = [paragraph(text('First.')), paragraph(text('Second.'))]
  expect(drawn(list('bulletList', two))).toMatch(
    /<li>\s*<p>First\.<\/p>\s*<p>Second\.<\/p>/,
  )
})

it.each([
  ['a part it doesn’t know', { type: 'new', text: 'Kept' }],
  [
    'one in code',
    { type: 'codeBlock', content: [{ type: 'new', content: [text('Kept')] }] },
  ],
  [
    'text right in a row',
    { type: 'table', content: [{ type: 'tableRow', content: [text('Kept')] }] },
  ],
  ['text right in a list', { type: 'bulletList', content: [text('Kept')] }],
  [
    'a card that only has data',
    paragraph({
      type: 'inlineCard',
      attrs: { data: { url: 'https://quay.example/Kept' } },
    }),
  ],
])('loses no word of %s', (_, node) => {
  expect(read(drawn(node))).toContain('Kept')
})

it('keeps every word below lists that are too deep to draw', () => {
  const timestamp = '1766793600000'
  let deep: object = {
    type: 'expand',
    attrs: { title: 'More' },
    content: [
      paragraph(
        { type: 'date', attrs: { timestamp } },
        { type: 'emoji', attrs: { shortName: ':ok:' } },
        {
          type: 'inlineCard',
          attrs: { data: { url: 'https://quay.example' } },
        },
      ),
      { type: 'media', attrs: { alt: 'plan.png' } },
    ],
  }
  for (let at = 0; at < 40; at += 1) deep = list('bulletList', [deep])
  const doc = JSON.stringify({ type: 'doc', content: [deep] })
  for (const one of [read(drawn(deep)), adfText(doc)])
    for (const part of [
      'More',
      '2025-12-27',
      ':ok:',
      'https://quay.example',
      'plan.png',
    ])
      expect(one).toContain(part)
})

it('makes nothing of the console’s own out of a stranger’s words', () => {
  const words = 'Ask @fn(state::get) or /skill:plan about #file(a.ts)'
  expect(drawn(paragraph(text(words)))).toBe(`<p>${words}</p>`)
})
