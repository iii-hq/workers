import { expect, it } from 'vitest'
import { fileLabel } from './file-label'

it.each([
  ['src/components/chat/timeline.ts', 'timeline.ts'],
  ['src/components/chat/', 'chat'],
  ['src/chat/index.ts', 'chat/index.ts'],
  ['index.ts', 'index.ts'],
  ['/repo/harness/README.md', 'harness/README.md'],
])('calls %s %s', (path, label) => {
  expect(fileLabel({ path })).toBe(label)
})

it('keeps the line', () => {
  expect(fileLabel({ path: 'src/a.ts', range: { from: 12, to: 15 } })).toBe(
    'a.ts:12-15',
  )
})
