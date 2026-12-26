import { expect, it, vi } from 'vitest'
import { parseFileDiff } from '@/lib/file-diff-parse'

vi.mock('@pierre/diffs', () => import('./pierre-diffs'))

it('is enough for a new file in the demo', () => {
  const name = 'notes.md'
  const { fileDiff } = parseFileDiff(
    { name, contents: '' },
    { name, contents: 'hello\n' },
    false,
  )
  expect(fileDiff.additionLines).toEqual(['hello\n'])
})
