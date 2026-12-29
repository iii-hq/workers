import { expect, it } from 'vitest'
import { quotedRanges } from './quoted-ranges'

it('marks a fence, a quoted line and a quote once', () => {
  expect(quotedRanges('a\n> b\n"c" `d`')).toEqual([
    { start: 2, end: 5 },
    { start: 6, end: 9 },
    { start: 10, end: 13 },
  ])
})
