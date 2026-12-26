import { expect, it } from 'vitest'
import { spokenText } from './spoken-text'

it.each([
  ['## Result\nDone', 'Result. Done'],
  [
    'Use **`npm test`**, _not_ snake_case, see [it](https://x.y/z).',
    'Use npm test, not snake_case, see it.',
  ],
  ['- [x] done\n- 2 * 3 * 4\n1. **last**', 'done. 2 * 3 * 4. last.'],
  ['`a || b` and `__init__`', 'a || b and __init__'],
  ['Look:\n```ts\nconst a = 1\n```\nNow', 'Look: Code block. Now'],
  ['- item\n    ```\n    code\n    ```\n- next', 'item. Code block. next.'],
  ['```npm test```\nand more', 'npm test and more'],
  [
    'See [`a_b.ts`](https://x.y/z) and **use `npm __t__` first**',
    'See a_b.ts and use npm __t__ first',
  ],
  ['1. ```sh\n   ls\n   ```\n2. next', 'Code block. next.'],
  ['```\nnever closed', 'Code block.'],
  [
    '| Shelf | Boxes |\n|---|--:|\n| North | 4 |\n\n---',
    'Shelf, Boxes. North, 4.',
  ],
  ['![A shelf](data:image/png;base64,AAAA)', 'Picture: A shelf.'],
])('speaks the words of %j and not the signs', (markdown, words) => {
  expect(spokenText(markdown)).toBe(words)
})

it('stops a long answer at a sentence, a word, or where it must', () => {
  const rest = ' … The rest is in the chat.'
  const sentences = spokenText('A sentence of words. '.repeat(100))
  expect(sentences).toMatch(/words\. … The rest is in the chat\.$/)
  expect(spokenText('word '.repeat(300))).toBe(
    `${'word '.repeat(120).trim()}${rest}`,
  )
  expect(spokenText(`はい ${'棚'.repeat(900)}`)).toHaveLength(600 + rest.length)
})

it('is quick with a long line of signs', () => {
  const started = performance.now()
  for (const sign of ['-', '*', '_', '`', '|', '[', '#', ' ', '**a', '- ']) {
    spokenText(`${sign.repeat(5_000)}x`)
  }
  expect(performance.now() - started).toBeLessThan(1_500)
})
