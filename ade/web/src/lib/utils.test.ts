import { expect, test } from 'vitest'
import { cn } from '@/lib/utils'

test('cn keeps the meta size beside an ink colour', () => {
  expect(cn('font-mono text-meta text-ink-faint')).toBe(
    'font-mono text-meta text-ink-faint',
  )
  expect(cn('text-meta', 'text-body')).toBe('text-body')
})

test('cn lets a caller colour a row that has the text of rows', () => {
  expect(cn('ink-row', 'text-alert')).toBe('text-alert')
  expect(cn('weight-row', 'font-medium')).toBe('font-medium')
  expect(cn('text-ink', 'ink-selected-foreground')).toBe(
    'ink-selected-foreground',
  )
})
