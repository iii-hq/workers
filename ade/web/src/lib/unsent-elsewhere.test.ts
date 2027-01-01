import { expect, it } from 'vitest'
import { writeMarks } from './attachments/marks'
import type { TranscriptItem } from './sessions/types'
import { isDraftIn, sentMessages } from './unsent-elsewhere'

const words = (text: string, ...files: string[]) => ({ text, files })

it('finds a draft in what was sent, also when it was written on', () => {
  const draft = words(' and by two ')
  for (const sent of [
    'and by two',
    'and by two, please',
    '> quote\n\nand by two',
  ])
    expect(isDraftIn(draft, words(sent)), sent).toBe(true)
  for (const sent of [
    '',
    'by two',
    'and by twofold',
    'hand by two',
    'and by 2',
  ])
    expect(isDraftIn(draft, words(sent)), sent).toBe(false)
})

/** `text` as it goes out with `files` at `offset`, and is read back. */
const sentWith = (text: string, offset: number, before = '', files = ['a']) => {
  const { prompt } = writeMarks(
    text,
    files.map((attachment_id) => ({
      attachment_id,
      offset,
    })) as unknown as Parameters<typeof writeMarks>[1],
  )
  const [sent] = sentMessages([
    {
      entry_id: 'e_1',
      message: {
        role: 'user',
        content: [
          { type: 'text', text: before + prompt },
          ...files.map((id) => ({
            type: 'file',
            attachment_id: id,
            name: `${id}.png`,
            mime: 'image/png',
          })),
        ],
      },
    } as unknown as TranscriptItem,
  ])
  return sent
}

// Prevents: a sent message that stands in the other browser as unsent again.
it.each([
  ['look at this and fix it', 12],
  ['これを直して', 3],
  ['look at this', 12],
])(
  'finds a draft whose file stands right behind a letter: %s',
  (text, offset) => {
    const sent = sentWith(text, offset)
    expect(sent.text.trim() === text).toBe(offset === text.length)
    expect(isDraftIn(words(text, 'a'), sent)).toBe(true)
    expect(isDraftIn(words(`${text}!`, 'a'), sent)).toBe(false)
    const quoted = sentWith(text, offset, '> before\n\n')
    expect(isDraftIn(words(text, 'a'), quoted)).toBe(true)
  },
)

it('finds one with two files right behind its command', () => {
  const text = '/review these two'
  const sent = sentWith(text, 7, '', ['a', 'b'])
  expect(sent.added).toHaveLength(2)
  expect(isDraftIn(words(text, 'a', 'b'), sent)).toBe(true)
  expect(isDraftIn(words('/reviewthese two', 'a', 'b'), sent)).toBe(false)
})

// Prevents: words nobody sent that leave the box, for a space's sake.
it('does not take words for others that differ in a space', () => {
  expect(isDraftIn(words('send now here'), words('send nowhere'))).toBe(false)
  expect(isDraftIn(words('send nowhere'), words('send now here'))).toBe(false)
  const sent = sentWith('look at this and fix it', 12)
  // A space of the person's own, and one beside a file that isn't the draft's.
  expect(isDraftIn(words('look at thisand fixit', 'a'), sent)).toBe(false)
  expect(isDraftIn(words('look at this and fix it'), sent)).toBe(false)
})

it('wants every file too, wherever each one went', () => {
  const draft = words('look', 'a', 'b')
  expect(isDraftIn(draft, words('look', 'a'))).toBe(false)
  expect(isDraftIn(draft, words('look', 'a'), words('', 'b'))).toBe(true)
  expect(isDraftIn(words(''), words(''))).toBe(true)
})
