/**
 * Texts made to be slow, as long as the worker lets one be: 20,000
 * characters each, a conversation of them, and all of it in the way on the
 * first page of a wide screen. None may end the app (work.ts says how that is
 * told), and the page still says what it is about.
 */
import { describe, expect, it } from 'vitest'
import { app, itemOf, type Json, leave, read, sent, WIDE, type World, world } from './fake'
import { look, NET, pressAll, type Step } from './work'

const LONG = 20_000
const fill = (piece: string, all = LONG) => piece.repeat(Math.ceil(all / piece.length)).slice(0, all)
/** Pieces that all differ, as many as fit. */
const each = (piece: (i: number) => string, all = LONG): string => {
  let out = ''
  for (let i = 0; ; i++) {
    const next = piece(i)
    if (out.length + next.length > all) return out
    out += next
  }
}
const uuid = (i: number) => `${String(i).padStart(8, '0')}-0a2d-4e1f-9b44-62b2a1d4e202`

const BROKEN: Record<string, string> = {
  'tags that never close': fill('<'),
  'pictures that never close': fill('![](a'),
  'badges that never close': fill('[!['),
  'one long address': `![](${fill('a')}`,
  'addresses with no end': fill(`![](${'a'.repeat(1990)} `),
  'links that never close': `#1 ${fill('[a](b')}`,
  brackets: `#1 ${fill('[')}`,
  bars: fill('|'),
  'a table of nothing': fill('| a | b |\n|--|--|\n'),
  'ticks alone': fill('`a\n'),
  ticks: fill('`a ``b '),
  folds: fill('<details>'),
  'folds, a line each': fill('<details>\n<summary>\n'),
  comments: fill('<!--x\n'),
  spaces: `${fill(' ')}x`,
  'a blank line each': fill(' \n'),
  numbers: fill('#1 '),
  'names with numbers': fill('a/b-c.d_'),
  attributes: fill('<img alt="a" src="b" '),
  'a tag of many attributes': `<img ${fill('src src= ')}>`,
  quotes: fill('> [!note]\n'),
  lines: fill('\n'),
}
/** What GitHub would draw, all of it. */
const VALID: Record<string, string> = {
  'one picture again and again': fill('![](https://github.com/a/b/raw/c/d)'),
  'pictures in a line': each((i) => `![](https://github.com/a/b/raw/c/${i})`),
  'pictures, a line each': each((i) => `![p${i}](https://github.com/a/b/raw/c/${i}.png)\n`),
  'pictures as tags': each(
    (i) =>
      `<img width="${200 + i}" height="${300 + i}" alt="p${i}" src="https://github.com/user-attachments/assets/${uuid(i)}">`,
  ),
  'before and after': `| Before | After |\n|---|---|\n${each((i) => `| ![a${i}](https://github.com/a/b/raw/c/${i}a) | ![b${i}](https://github.com/a/b/raw/c/${i}b) |\n`)}`,
  recordings: each((i) => `https://github.com/user-attachments/assets/${uuid(i)}\n\n`),
  'folds with a picture': each(
    (i) => `<details><summary>F${i}</summary>\n\n![p${i}](https://github.com/a/b/raw/c/${i})\n\n</details>\n`,
  ),
  'folds in folds': `${each((i) => `<details><summary>F${i}</summary>\n\nword ${i}\n\n`)}`,
  'links to others': each((i) => `[a${i}](https://acme.example/${i}) #${i} `),
  'code in words': each((i) => `\`a${i}\` <b>b${i}</b> `),
  'a table': `| a | b | c |\n|---|---|---|\n${each((i) => `| ${i} | <b>${i}</b> | #${i} |\n`)}`,
  headings: each((i) => `# ${i}\n\n<h2>h${i}</h2>\n\n`),
}

const PULL = { repo: 'acme/shop', number: 482 }
const mount = (page: string, params: Json): Step => ['open', (host) => host.mount(page, params)]
const more = () => pressAll('more-text', 5)
const entry = (i: number, body: string): Json => ({
  kind: 'comment',
  id: 9000 + i,
  at: '2026-12-18T17:00:00Z',
  who: { login: `p${i}`, name: null, bot: false },
  body,
})

describe('the text of an issue or a pull request', () => {
  it.each(Object.entries({ ...BROKEN, ...VALID }))('%s', async (name, body) => {
    const w = world()
    itemOf(w, 482).body = body
    await look(name, () => app(w, NET), [
      mount('item', PULL),
      ...more(),
      ['say', async (host) => expect(read(host, 'title')).toEqual(['Retry warehouse-api with backoff'])],
    ])
  })
})

describe('everywhere a stranger writes', () => {
  /** An issue of one stranger who mentions the person, with a conversation of them: all that waits. */
  const alone = (body: string): World => {
    const w = world()
    for (const n of [482, 477]) leave(w, n)
    for (const n of [95, 96]) leave(w, n, 'acme/mailer')
    for (const n of [205, 212]) leave(w, n, 'acme/billing')
    const item = itemOf(w, 478)
    item.body = body
    // The newest are kept whole.
    item.talk = sent(Array.from({ length: 80 }, (_, i) => entry(79 - i, body))).reverse()
    return w
  }
  it.each(Object.entries(VALID))('80 comments of %s, on a wide first page and on a phone', async (name, body) => {
    const w = alone(body)
    await look(`desk, ${name}`, () => app(w, { ...WIDE, ...NET }), [
      mount('root', {}),
      ...more().slice(0, 2),
      ...pressAll('earlier', 3),
    ])
    await look(`phone, ${name}`, () => app(w, NET), [
      mount('item', { repo: 'acme/shop', number: 478 }),
      ...pressAll('earlier', 3),
    ])
  })

  it.each(Object.entries(VALID))('an artifact of %s', async (name, body) => {
    const w = world()
    const made = w.day['github::pr::artifact {"artifact":1,"number":482,"repo":"acme/shop"}']
    made.body = body
    const at = { ...PULL, artifact: 1 }
    await look(`artifact, ${name}`, () => app(w, NET), [mount('artifact', at), ...more()])
    await look(`gallery, ${name}`, () => app(w, { ...WIDE, ...NET }), [mount('artifact', at)])
    await look(`picture, ${name}`, () => app(w, NET), [
      mount('picture', { ...at, url: 'https://github.com/a/b/raw/c/1' }),
    ])
  })

  it.each(Object.entries(VALID))('threads on lines of %s', async (name, body) => {
    const w = world()
    const files = w.day['github::pr::files {"number":482,"patches":true,"repo":"acme/shop"}']
    const [thread] = files.threads
    // Twelve of them whole: eight on one line, and a long one.
    const all = sent(Array.from({ length: 160 }, (_, i) => entry(i, body)))
    files.threads = Array.from({ length: 20 }, (_, i) => ({
      ...thread,
      comment_id: i + 1,
      line: i < 8 ? 40 : 40 + (i % 8),
      comments: i === 8 ? all.slice(8, 60) : [all[i], all[60 + i]],
    }))
    await look(`file, ${name}`, () => app(w, NET), [
      mount('file', { ...PULL, path: 'inventory/src/sync.ts' }),
      ...pressAll('more-lines', 4),
      ...pressAll('more-of-it', 4),
      ...pressAll('whole-thread', 1),
      ...pressAll('more-of-it', 4),
    ])
  })
})
