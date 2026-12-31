import { expect, it } from 'vitest'
import { readMarks, writeMarks } from './attachments/marks'
import { isDraftIn } from './unsent-elsewhere'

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

// Prevents: a sent message that stands in the other browser as unsent again.
it.each([
  ['look at this and fix it', 12],
  ['これを直して', 3],
])(
  'finds a draft whose file stands right behind a letter: %s',
  (text, offset) => {
    const { prompt } = writeMarks(text, [
      { attachment_id: 'a', offset } as Parameters<
        typeof writeMarks
      >[1][number],
    ])
    const sent = readMarks(prompt, [
      { id: 'a', attachmentId: 'a', name: 'a.png', type: 'image/png', size: 1 },
    ])
    expect(sent.text).not.toBe(text)
    expect(isDraftIn(words(text, 'a'), words(sent.text, 'a'))).toBe(true)
    expect(isDraftIn(words(`${text}!`, 'a'), words(sent.text, 'a'))).toBe(false)
  },
)

it('wants every file too, wherever each one went', () => {
  const draft = words('look', 'a', 'b')
  expect(isDraftIn(draft, words('look', 'a'))).toBe(false)
  expect(isDraftIn(draft, words('look', 'a'), words('', 'b'))).toBe(true)
  expect(isDraftIn(words(''), words(''))).toBe(true)
})
