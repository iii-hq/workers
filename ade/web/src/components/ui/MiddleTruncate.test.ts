import { expect, it } from 'vitest'
import { splitForMiddleTruncate } from './MiddleTruncate'

// Prevents: a long name cut where its end, which tells it apart, is lost.
it('keeps a word of the end, and leaves a short name whole', () => {
  expect(splitForMiddleTruncate('customer-portal-frontend-machine')).toEqual({
    head: 'customer-portal-frontend-',
    tail: 'machine',
  })
  expect(splitForMiddleTruncate('workers')).toBeNull()
})

// Prevents: half an emoji on each side of the cut.
it('never cuts inside a character', () => {
  const family = '👨‍👩‍👧‍👦'
  const split = splitForMiddleTruncate(`a name with ${family}`, 3)
  expect(split && split.head + split.tail).toBe(`a name with ${family}`)
  expect(split?.tail).toBe(family)
})
