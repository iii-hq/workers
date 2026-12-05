import { describe, expect, it } from 'vitest'
import { highlightLines, kindOfScope, resolveLanguage } from '../src/render/highlight'
import { type Block, type Inline, parseInline, parseMarkdown, plainText } from '../src/render/markdown'

const para = (md: string): Inline[] => {
  const blocks = parseMarkdown(md)
  expect(blocks).toHaveLength(1)
  const b = blocks[0]
  if (b.type !== 'paragraph') throw new Error(`not a paragraph: ${b.type}`)
  return b.children
}

const t = (text: string): Inline => ({ type: 'text', text })

describe('markdown blocks', () => {
  it('reads ATX and setext headings', () => {
    expect(parseMarkdown('# One\n## Two ##\n###### Six')).toEqual([
      { type: 'heading', level: 1, children: [t('One')] },
      { type: 'heading', level: 2, children: [t('Two')] },
      { type: 'heading', level: 6, children: [t('Six')] },
    ])
    expect(parseMarkdown('Title\n=====\n\nSub\n---')).toEqual([
      { type: 'heading', level: 1, children: [t('Title')] },
      { type: 'heading', level: 2, children: [t('Sub')] },
    ])
    expect(parseMarkdown('#hashtag')[0].type).toBe('paragraph')
  })

  it('splits paragraphs on blank lines and keeps soft and hard breaks', () => {
    expect(parseMarkdown('a\nb\n\nc').map((b) => b.type)).toEqual(['paragraph', 'paragraph'])
    expect(para('a\nb')).toEqual([t('a'), { type: 'softbreak' }, t('b')])
    expect(para('a  \nb')).toEqual([t('a'), { type: 'break' }, t('b')])
    expect(para('a\\\nb')).toEqual([t('a'), { type: 'break' }, t('b')])
  })

  it('reads fenced and indented code', () => {
    expect(parseMarkdown('```ts\nconst a = 1\n\nlet b\n```')).toEqual([
      { type: 'code', lang: 'ts', text: 'const a = 1\n\nlet b' },
    ])
    expect(parseMarkdown('~~~\n``` not a close\n~~~')).toEqual([{ type: 'code', lang: null, text: '``` not a close' }])
    expect(parseMarkdown('    indented\n      more')).toEqual([{ type: 'code', lang: null, text: 'indented\n  more' }])
    // An unclosed fence runs to the end.
    expect(parseMarkdown('```\nopen')).toEqual([{ type: 'code', lang: null, text: 'open' }])
  })

  it('reads blockquotes with lazy lines', () => {
    const [q] = parseMarkdown('> quoted\nlazy\n> > nested')
    expect(q.type).toBe('quote')
    if (q.type !== 'quote') return
    expect(q.children[0]).toEqual({ type: 'paragraph', children: [t('quoted'), { type: 'softbreak' }, t('lazy')] })
    expect(q.children[1].type).toBe('quote')
  })

  it('reads tight and loose lists, nesting and the start number', () => {
    const [tight] = parseMarkdown('- a\n- b\n  - c')
    expect(tight).toMatchObject({ type: 'list', ordered: false, tight: true })
    if (tight.type !== 'list') return
    expect(tight.items).toHaveLength(2)
    expect(tight.items[1].children[1]).toMatchObject({ type: 'list', items: [{ checked: null }] })

    const [loose] = parseMarkdown('1. one\n\n2. two')
    expect(loose).toMatchObject({ type: 'list', ordered: true, start: 1, tight: false })

    const [started] = parseMarkdown('7) seven\n8) eight')
    expect(started).toMatchObject({ type: 'list', ordered: true, start: 7 })

    // A different bullet starts a new list.
    expect(parseMarkdown('- a\n+ b').map((b) => b.type)).toEqual(['list', 'list'])
    // A paragraph continues lazily inside an item.
    const [lazy] = parseMarkdown('- a\nb')
    if (lazy.type !== 'list') throw new Error('no list')
    expect(lazy.items[0].children[0]).toEqual({ type: 'paragraph', children: [t('a'), { type: 'softbreak' }, t('b')] })
  })

  it('reads GFM task items', () => {
    const [list] = parseMarkdown('- [ ] todo\n- [x] done\n- plain')
    if (list.type !== 'list') throw new Error('no list')
    expect(list.items.map((i) => i.checked)).toEqual([false, true, null])
    expect(list.items[0].children[0]).toEqual({ type: 'paragraph', children: [t('todo')] })
  })

  it('reads GFM tables with alignment', () => {
    const [table] = parseMarkdown('| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 \\| x | 3 |\n| only |')
    expect(table).toEqual({
      type: 'table',
      align: ['left', 'center', 'right'],
      head: [[t('a')], [t('b')], [t('c')]],
      rows: [
        [[t('1')], [t('2 | x')], [t('3')]],
        [[t('only')], [], []],
      ],
    })
    // Without a delimiter row it is a paragraph.
    expect(parseMarkdown('a | b\nc | d')[0].type).toBe('paragraph')
  })

  it('reads thematic breaks', () => {
    expect(parseMarkdown('***\n- - -\n___')).toEqual([{ type: 'rule' }, { type: 'rule' }, { type: 'rule' }])
  })

  it('keeps raw HTML as text', () => {
    const blocks = parseMarkdown('<script>alert(1)</script>\n\n<div>x</div>')
    expect(blocks).toEqual([
      { type: 'paragraph', children: [t('<script>alert(1)</script>')] },
      { type: 'paragraph', children: [t('<div>x</div>')] },
    ])
  })
})

describe('markdown inlines', () => {
  it('reads emphasis, strong and strikethrough', () => {
    expect(para('*a* _b_ **c** __d__ ~~e~~')).toEqual([
      { type: 'em', children: [t('a')] },
      t(' '),
      { type: 'em', children: [t('b')] },
      t(' '),
      { type: 'strong', children: [t('c')] },
      t(' '),
      { type: 'strong', children: [t('d')] },
      t(' '),
      { type: 'del', children: [t('e')] },
    ])
    expect(para('***both***')).toEqual([{ type: 'em', children: [{ type: 'strong', children: [t('both')] }] }])
    expect(para('*a **b** c*')).toEqual([
      { type: 'em', children: [t('a '), { type: 'strong', children: [t('b')] }, t(' c')] },
    ])
    // Intraword underscores are text; a lone star is text.
    expect(para('snake_case_name')).toEqual([t('snake_case_name')])
    expect(para('2 * 3 * 4')).toEqual([t('2 * 3 * 4')])
    expect(para('**open')).toEqual([t('**open')])
  })

  it('reads code spans', () => {
    expect(para('a `b` c')).toEqual([t('a '), { type: 'code', text: 'b' }, t(' c')])
    expect(para('`` a ` b ``')).toEqual([{ type: 'code', text: 'a ` b' }])
    expect(para('`*not em*`')).toEqual([{ type: 'code', text: '*not em*' }])
    expect(para('`open')).toEqual([t('`open')])
  })

  it('reads inline links and images', () => {
    expect(para('[text](https://a.dev "Title")')).toEqual([
      { type: 'link', href: 'https://a.dev', title: 'Title', children: [t('text')] },
    ])
    expect(para('[a *b*](</with space>)')).toEqual([
      { type: 'link', href: '/with space', title: null, children: [t('a '), { type: 'em', children: [t('b')] }] },
    ])
    expect(para('[p](a(b)c)')).toEqual([{ type: 'link', href: 'a(b)c', title: null, children: [t('p')] }])
    expect(para('![alt *text*](img.png)')).toEqual([{ type: 'image', href: 'img.png', title: null, alt: 'alt text' }])
    expect(para('[not a link]')).toEqual([t('[not a link]')])
  })

  it('passes a javascript: destination through as written', () => {
    expect(para('[x](javascript:alert(1))')).toEqual([
      { type: 'link', href: 'javascript:alert(1)', title: null, children: [t('x')] },
    ])
  })

  it('reads reference links', () => {
    const blocks = parseMarkdown('See [the docs][d], [D] and [d][].\n\n[d]: https://docs.dev "Docs"')
    expect(blocks).toHaveLength(1)
    const link = { type: 'link', href: 'https://docs.dev', title: 'Docs' }
    expect(blocks[0]).toEqual({
      type: 'paragraph',
      children: [
        t('See '),
        { ...link, children: [t('the docs')] },
        t(', '),
        { ...link, children: [t('D')] },
        t(' and '),
        { ...link, children: [t('d')] },
        t('.'),
      ],
    })
  })

  it('reads autolinks and bare URLs', () => {
    expect(para('<https://a.dev/x?y=1>')).toEqual([
      { type: 'link', href: 'https://a.dev/x?y=1', title: null, children: [t('https://a.dev/x?y=1')] },
    ])
    expect(para('<me@a.dev>')).toEqual([
      { type: 'link', href: 'mailto:me@a.dev', title: null, children: [t('me@a.dev')] },
    ])
    expect(para('go to https://a.dev/path.')).toEqual([
      t('go to '),
      { type: 'link', href: 'https://a.dev/path', title: null, children: [t('https://a.dev/path')] },
      t('.'),
    ])
    expect(para('(see www.a.dev)')).toEqual([
      t('(see '),
      { type: 'link', href: 'http://www.a.dev', title: null, children: [t('www.a.dev')] },
      t(')'),
    ])
    expect(para('xhttps://a.dev')).toEqual([t('xhttps://a.dev')])
    // No link inside a link.
    expect(para('[https://a.dev](https://b.dev)')).toEqual([
      { type: 'link', href: 'https://b.dev', title: null, children: [t('https://a.dev')] },
    ])
  })

  it('reads backslash escapes and entities', () => {
    expect(para('\\*not em\\* \\[x\\] \\\\')).toEqual([t('*not em* [x] \\')])
    expect(para('&amp; &lt; &gt; &quot; &#39; &#x41; &copy; &bogus;')).toEqual([t('& < > " \' A © &bogus;')])
    expect(para('&#0;')).toEqual([t('�')])
  })

  it('gives plain text', () => {
    expect(plainText(parseInline('a **b** `c` [d](e)'))).toBe('a b c d')
  })

  it('stays linear on long input', () => {
    const big = '*a* '.repeat(20000)
    const started = Date.now()
    const blocks: Block[] = parseMarkdown(big)
    expect(blocks).toHaveLength(1)
    expect(Date.now() - started).toBeLessThan(3000)
  })
})

describe('code colouring', () => {
  it('resolves languages', () => {
    expect(resolveLanguage('TSX')).toBe('typescript')
    expect(resolveLanguage('rs')).toBe('rust')
    expect(resolveLanguage('sh')).toBe('bash')
    expect(resolveLanguage('toml')).toBe('ini')
    expect(resolveLanguage('patch')).toBe('diff')
    expect(resolveLanguage('brainfudge')).toBeNull()
    expect(resolveLanguage(null)).toBeNull()
  })

  it('maps scopes like the app', () => {
    expect(kindOfScope('hljs-keyword', 'typescript')).toBe('keyword')
    expect(kindOfScope('hljs-title class_', 'typescript')).toBe('type')
    expect(kindOfScope('hljs-title function_', 'typescript')).toBe('title')
    expect(kindOfScope('hljs-variable language_', 'typescript')).toBe('keywordItalic')
    expect(kindOfScope('hljs-variable constant_', 'typescript')).toBe('number')
    expect(kindOfScope('hljs-attr', 'json')).toBe('number')
    expect(kindOfScope('hljs-attr', 'typescript')).toBe('attr')
    expect(kindOfScope('hljs-subst', 'typescript')).toBeNull()
  })

  it('colours code into lines of segments', () => {
    const lines = highlightLines('const a = "x" // hi\nlet b = 2', 'ts')
    expect(lines).toHaveLength(2)
    expect(lines[0].segments).toContainEqual({ text: 'const', kind: 'keyword' })
    expect(lines[0].segments).toContainEqual({ text: '"x"', kind: 'string' })
    expect(lines[0].segments).toContainEqual({ text: '// hi', kind: 'comment' })
    expect(lines[1].segments).toContainEqual({ text: '2', kind: 'number' })
    expect(lines.map((l) => l.segments.map((s) => s.text).join(''))).toEqual(['const a = "x" // hi', 'let b = 2'])
  })

  it('keeps a scope open across lines and decodes entities', () => {
    const lines = highlightLines('/* a <b> &\n c */ x', 'js')
    expect(lines[0].segments).toEqual([{ text: '/* a <b> &', kind: 'comment' }])
    expect(lines[1].segments[0]).toEqual({ text: ' c */', kind: 'comment' })
  })

  it('draws a diff by line and unknown languages plain', () => {
    expect(highlightLines('--- a\n+++ b\n@@ -1 +1 @@\n-old\n+new\n same', 'diff').map((l) => l.diff)).toEqual([
      'head',
      'head',
      'hunk',
      'del',
      'add',
      null,
    ])
    expect(highlightLines('a < b\n', 'nope')).toEqual([
      { segments: [{ text: 'a < b', kind: null }], diff: null },
      { segments: [], diff: null },
    ])
  })
})
