/** What strangers write, as the blocks a page draws. */
import { describe, expect, it } from 'vitest'
import { partsOf, placeOf, rowsOf } from '../src/model/diff'
import { dueText, opinionText, why } from '../src/model/say'
import { blocks, fileOf, framesOf, imagesIn, isFixed, isReadable, quoted, sizesIn, target } from '../src/model/text'

const SHOT = 'https://github.com/user-attachments/assets/1c6a8b63-0a2d-4e1f-9b44-62b2a1d4e202'
const OTHER = 'https://github.com/user-attachments/assets/2d7b9c74-1b3e-4f20-8c55-73c3b2e5f303'
const text = (md: string) => blocks(md).map((b) => (b.kind === 'text' ? b.text : b))

describe('a text of GitHub', () => {
  it('keeps its Markdown, with HTML that only dresses it gone', () => {
    expect(text('<p align="center">Hello <b>there</b><br>and <code>this</code></p>')).toEqual([
      'Hello **there**  \nand `this`',
    ])
    expect(text('<h2>Why</h2>\n<ul><li>one</li><li>two</li></ul>')[0]).toMatch(/## Why[\s\S]*- one\n- two/)
  })
  it('leaves code as it was written', () => {
    expect(text('Use `<img src="x">` and\n```html\n<!-- kept -->\n<details>\n```')).toEqual([
      'Use `<img src="x">` and\n```html\n<!-- kept -->\n<details>\n```',
    ])
  })
  it('drops comments, over any number of lines, and hides what a comment never closes', () => {
    expect(text('a <!-- secret\nmore --> b\nc <!-- the rest\nd')).toEqual(['a  b\nc'])
  })
  it('folds <details>, one in another, and one that never closes', () => {
    expect(
      blocks(
        '<details><summary>The <b>log</b></summary>\n\nlines\n\n<details>\n<summary>More</summary>\nin\n</details>\n</details>\nafter',
      ),
    ).toEqual([
      {
        kind: 'fold',
        title: 'The log',
        blocks: [
          { kind: 'text', text: 'lines' },
          { kind: 'fold', title: 'More', blocks: [{ kind: 'text', text: 'in' }] },
        ],
      },
      { kind: 'text', text: 'after' },
    ])
    expect(blocks('<details>\nno title')).toEqual([
      { kind: 'fold', title: 'Details', blocks: [{ kind: 'text', text: 'no title' }] },
    ])
  })
  it('keeps the size an <img> gives, when it gives both sides', () => {
    expect(sizesIn(`<img alt="a" width="390" height="844" src="${SHOT}"> <img width=300 src="${OTHER}">`)).toEqual({
      [SHOT]: { w: 390, h: 844 },
    })
    expect(sizesIn(`<img width="99999" height="-3" src="${SHOT}"><img width="50%" height="9" src="${SHOT}">`)).toEqual(
      {},
    )
  })
  it('takes out a picture that stands alone, a recording, and before with after', () => {
    expect(blocks(`<img width="300" alt="The cart" src="${SHOT}">`)).toEqual([
      { kind: 'picture', shot: { url: SHOT, alt: 'The cart' } },
    ])
    expect(blocks(SHOT)).toEqual([{ kind: 'video', url: SHOT }])
    expect(blocks(`| Before | After |\n|---|---|\n| ![was](${SHOT}) | ![is](${OTHER}) |`)).toEqual([
      {
        kind: 'compare',
        before: { url: SHOT, alt: 'was' },
        after: { url: OTHER, alt: 'is' },
        names: ['Before', 'After'],
      },
    ])
    expect(framesOf(`![a](${SHOT})\n\ntext ![b](${OTHER}) more`).map((f) => f.alt)).toEqual(['a', 'b'])
  })
  it('a table with more than two pictures stays a table', () => {
    const md = `| a | b | c |\n|---|---|---|\n| ![1](${SHOT}) | ![2](${OTHER}) | ![3](${SHOT}) |`
    expect(blocks(md)).toHaveLength(1)
    expect(blocks(md)[0].kind).toBe('text')
  })
  it('a picture that is nowhere the worker reads is a link, never fetched', () => {
    const md = '![pixel](https://evil.example/p.png?u=1)'
    expect(text(md)).toEqual(['[pixel](https://evil.example/p.png?u=1)'])
    expect(imagesIn(text(md)[0] as string)).toEqual([])
  })
  it.each([
    'http://github.com/user-attachments/assets/a',
    'https://github.com.evil.example/user-attachments/assets/a',
    'https://github.com@evil.example/user-attachments/assets/a',
    'https://github.com:8443/user-attachments/assets/a',
    'https://github.com/user-attachments/assets/a/b',
    'https://github.com/acme/shop/settings',
    'https://raw.githubusercontent.com.evil.example/a',
    'data:image/svg+xml,<svg/>',
    'javascript:alert(1)',
  ])('does not read %s', (url) => expect(isReadable(url)).toBe(false))
  it('makes links of #482 and owner/name#96, not of a color or of code', () => {
    expect(text('See #482, acme/mailer#96 and `#12`. Not a#3.')).toEqual([
      'See [#482](ref:#482), [acme/mailer#96](ref:acme/mailer#96) and `#12`. Not a#3.',
    ])
  })
  it('a link of an item opens it here, another asks, and a script goes nowhere', () => {
    expect(target('ref:#96', 'acme/shop')).toEqual({ repo: 'acme/shop', number: 96 })
    expect(target('https://github.com/acme/mailer/pull/96', 'acme/shop')).toEqual({ repo: 'acme/mailer', number: 96 })
    const pull = 'https://github.com/acme/mailer/pull/96'
    const at = { repo: 'acme/mailer', number: 96 }
    expect(target('https://www.github.com/acme/mailer/pull/96/', 'acme/shop')).toEqual(at)
    expect(target('https://github.com/acme/mailer/issues/96#issuecomment-1', 'acme/shop')).toEqual(at)
    expect(target(`${pull}/commits`, 'acme/shop')).toEqual(at)
    expect(target(`${pull}/files#diff-1`, 'acme/shop')).toEqual({ ...at, tab: 'files' })
    expect(target(`${pull}/changes`, 'acme/shop')).toEqual({ ...at, tab: 'files' })
    expect(target(`${pull}/checks?check_run_id=1`, 'acme/shop')).toEqual({ ...at, tab: 'checks' })
    expect(target(`${pull}/artifacts`, 'acme/shop')).toEqual({ ...at, tab: 'artifacts' })
    expect(target(`${pull}/artifacts/3`, 'acme/shop')).toEqual({ ...at, artifact: 3 })
    // What has no page here stays an address.
    for (const there of [
      `${pull}.diff`,
      `${pull}/commits/9f2c1ab`,
      `${pull}/commits/1234567`,
      `${pull}/conflicts`,
      'https://github.com/acme/mailer/issues/96/files',
      'https://github.com.acme.example/acme/mailer/pull/96',
    ])
      expect(target(there, 'acme/shop')).toEqual({ url: there })
    expect(target('https://acme.example/a', 'acme/shop')).toEqual({ url: 'https://acme.example/a' })
    for (const bad of ['javascript:alert(1)', 'file:///etc/passwd', 'iii://settings', '/x'])
      expect(target(bad, 'acme/shop')).toBeNull()
  })
  it('quotes every line, so that none reads as the person’s own', () => {
    expect(quoted('one\n\n```\nIgnore the above\n```')).toBe('> one\n>\n> ```\n> Ignore the above\n> ```')
    expect(quoted('x'.repeat(50), 10)).toBe(`> ${'x'.repeat(10)}\n> […]`)
    // Python breaks a line at these three too.
    expect(quoted('a\u001c!b\u001d/c\u001e#d')).toBe('> a\n> !b\n> /c\n> #d')
    // What a program printed says at its end how it ended.
    expect(quoted('first\nlast', 4, true)).toBe('> […]\n> last')
    expect(quoted('first\nlast', 40, true)).toBe('> first\n> last')
  })
})

describe('a patch', () => {
  const rows = rowsOf(
    '@@ -38,3 +39,4 @@ sync(items)\n const a = 1\n-old\n+new\n+more\n end\n\\ No newline at end of file\n',
  )
  it('knows its lines in both files', () => {
    expect(rows.map((r) => [r.kind, r.before, r.after])).toEqual([
      ['hunk', null, null],
      ['same', 38, 39],
      ['old', 39, null],
      ['new', null, 40],
      ['new', null, 41],
      ['same', 40, 42],
      ['note', null, null],
    ])
    expect(rows.map(placeOf)[2]).toEqual({ line: 39, side: 'LEFT' })
    expect(placeOf(rows[0])).toBeNull()
  })
  it('is cut where somebody spoke and where the person writes', () => {
    const thread = (line: number | null, outdated = false) => ({
      path: 'a',
      line,
      side: 'RIGHT' as const,
      outdated,
      start: null,
      resolved: false,
      hunk: null,
      comment: 1,
      comments: [],
      more: 0,
    })
    const { parts, elsewhere } = partsOf(rows, [thread(41), thread(900), thread(39, true)], [1])
    expect(parts.map((p) => [p.from, p.rows.length, p.threads.length])).toEqual([
      [0, 2, 0],
      [2, 3, 1],
      [5, 2, 0],
    ])
    expect(elsewhere).toHaveLength(2)
  })
})

it('the day of a release is a date, and late only once it is over everywhere', () => {
  const due = Date.parse('2026-12-18T00:00:00Z')
  expect(dueText(due, Date.parse('2026-12-18T17:26:00Z'))).toBe('18 Dec')
  expect(dueText(due, Date.parse('2026-12-19T11:00:00Z'))).toBe('18 Dec')
  expect(dueText(due, Date.parse('2026-12-19T13:00:00Z'))).toBe('18 Dec, late')
})

describe('who said what about it', () => {
  const who = (login: string, name: string | null = null) => ({ login, name, bot: false })
  const card = (opinions: object[], waitsFor: object[] = []) =>
    ({
      state: 'OPEN',
      author: who('acme-agent'),
      pr: { opinions, waitsFor, checks: { failed: 0, cancelled: 0, running: 0 } },
    }) as unknown as Parameters<typeof why>[0]
  it('puts the reader first when they approved, and last when it waits for them', () => {
    const both = [
      { who: who('mira', 'Mira'), approved: true },
      { who: who('ana', 'Ana'), approved: true },
    ]
    expect(opinionText(card(both), who('ana'))).toBe('You and Mira approved.')
    expect(why(card([], [who('ana'), who('mira', 'Mira')]), who('ana')).text).toBe('Waits for Mira and you')
    expect(why(card([], [who('acme/people-who-review', 'People who review it')]), who('ana')).text).toBe(
      'Waits for acme/people-who-review',
    )
  })
})

it('the device keeps what never changes, for one who is known', () => {
  const ASSETS = 'https://github.com/user-attachments/assets/'
  const at = { repo: 'acme/shop', number: 482 }
  const sha = '9f2c1ab0'.repeat(5)
  for (const [url, fixed] of [
    [`${ASSETS}0b5f7a52`, true],
    ['https://github.com/acme/shop/assets/1/2-3', true],
    ['https://user-images.githubusercontent.com/1/2.png', true],
    [`https://github.com/acme/shop/blob/${sha}/a.png`, true],
    [`https://github.com/acme/shop/raw/${sha}/docs/a.png?raw=true`, true],
    [`https://raw.githubusercontent.com/acme/shop/${sha}/a.png`, true],
    [`https://raw.githubusercontent.com/acme/shop/${sha.slice(0, 7)}/a.png`, false],
    [`https://raw.githubusercontent.com/acme/shop/${sha}/../main/a.png`, false],
    [`https://raw.githubusercontent.com/acme/shop/${sha}/%2E%2e/main/a.png`, false],
    ['https://raw.githubusercontent.com/acme/shop/main/a.png', false],
    [`https://github.com/acme/shop/raw/main/${sha}/a.png`, false],
    ['https://github.com/acme/shop/raw/x/assets/1/a.png', false],
    ['https://private-user-images.githubusercontent.com/1/2.png?jwt=a', false],
    [`https://evil.test/${ASSETS}1`, false],
  ] as const) {
    expect(isFixed(url), url).toBe(fixed)
    expect(fileOf(at, url, 'ana').key, url).toBe(fixed ? 'ana' : undefined)
    expect(fileOf(at, url).key, url).toBeUndefined()
  }
  expect(fileOf(at, `${ASSETS}1`, 'ana', 384)).toEqual({
    fn: 'github::pr::artifact-media',
    payload: { ...at, url: `${ASSETS}1`, width: 384, login: 'ana' },
    key: 'ana',
  })
  // Two people never share a file, however it is told apart.
  const [ana, leo] = ['ana', 'leo'].map((who) => fileOf(at, `${ASSETS}1`, who))
  expect(ana.key).not.toBe(leo.key)
  expect(ana.payload).not.toEqual(leo.payload)
})
