import { expect, it } from 'vitest'
import { messageWith } from './message-draft'

it.each([
  ['the person’s words', 'half a thought', undefined, 'half a thought\n\n@x'],
  ['with nothing written yet', '', undefined, '@x'],
  ['on a line of its own', 'half a thought', 'line', 'half a thought\n@x'],
  ['the first line', ' ', 'line', '@x'],
  ['inside the sentence', 'look at', 'inline', 'look at @x '],
  ['after a space', 'look at ', 'inline', 'look at @x '],
  ['the first word', '', 'inline', '@x '],
  ['never on a fence', '```\na\n```', 'inline', '```\na\n```\n@x '],
] as const)('%s', (_where, message, join, result) => {
  expect(messageWith(message, { text: '@x', join })).toBe(result)
})

it('keeps the indent and the blank lines of a block brought back line by line', () => {
  const block = '```ts\nif (a) {\n\n  b()\n}\n```'
  const message = ['', ...block.split('\n')].reduce(
    (before, text) => messageWith(before, { text, join: 'line' }),
    'half a thought',
  )
  expect(message).toBe(`half a thought\n\n${block}`)
})
