import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { spoken } from './spoken'

const cases: { is: string; text: string; words: string }[] = JSON.parse(
  readFileSync(
    new URL(
      '../../../../../crates/activity/fixtures/spoken.json',
      import.meta.url,
    ),
    'utf8',
  ),
)

describe('what an agent wrote, in words', () => {
  it.each(cases)('$is', ({ text, words }) => {
    expect(spoken(text)).toBe(words)
  })
})
