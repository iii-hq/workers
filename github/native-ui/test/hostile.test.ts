/** Texts made to be slow, on the engine the devices have: each step of the page has 250 ms. */
import { expect, it } from 'vitest'
import { app, read, world } from './fake'

const MANY = 60_000
const fill = (piece: string, all = MANY) => piece.repeat(Math.ceil(all / piece.length)).slice(0, all)
const TEXTS: Record<string, string> = {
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
  numbers: fill('#1 '),
  'names with numbers': fill('a/b-c.d_'),
  attributes: fill('<img alt="a" src="b" '),
  'a tag of many attributes': `<img ${fill('src src= ')}>`,
  quotes: fill('> [!note]\n'),
  lines: fill('\n'),
}
it.each(Object.keys(TEXTS))('%s', async (name) => {
  const w = world()
  w.day['github::item {"number":482,"repo":"acme/shop"}'].body = TEXTS[name]
  const host = await app(w)
  await host.mount('item', { repo: 'acme/shop', number: 482 })
  await host.settle()
  expect(read(host, 'title')).toEqual(['Retry warehouse-api with backoff'])
  expect([host.exceptions, host.violations, host.failed]).toEqual([[], [], null])
  host.dispose()
})
