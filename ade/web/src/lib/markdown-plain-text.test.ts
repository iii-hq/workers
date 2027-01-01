import { expect, it } from 'vitest'
import { markdownPlainText } from './markdown-plain-text'

it.each([
  ['I will read **both** `a.ts` files.', 'I will read both a.ts files.'],
  ['# Plan\n\n- one\n- two', 'Plan one two'],
  ['See [the docs](https://example.com).', 'See the docs.'],
  [
    'Run this:\n\n```sh\nrm -rf build\n```\n\nThen wait.',
    'Run this: Code block. Then wait.',
  ],
  ['| Fruit | Count |\n| --- | --- |\n| Pears | 5 |', 'Fruit Count Pears 5'],
])('says %j as words', (markdown, words) => {
  expect(markdownPlainText(markdown)).toBe(words)
})
