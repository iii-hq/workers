import { expect, it } from 'vitest'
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

it('wants every file too, wherever each one went', () => {
  const draft = words('look', 'a', 'b')
  expect(isDraftIn(draft, words('look', 'a'))).toBe(false)
  expect(isDraftIn(draft, words('look', 'a'), words('', 'b'))).toBe(true)
  expect(isDraftIn(words(''), words(''))).toBe(true)
})
