import { DiffHunksRenderer, preloadHighlighter } from '@pierre/diffs'
import { expect, it } from 'vitest'
import { FILE_DIFF_THEME } from '@/lib/file-diff-theme'
import type { ChangedFile } from '../../types'
import { parsePatch } from './patch'

const file = (patch: string): ChangedFile => ({
  path: 'src/tide.ts',
  status: 'modified',
  patch,
})
const BEFORE = file(`@@ -1,2 +1,2 @@
-  const low = 1
+const low = 1
-const high = 3
+const high = 4`)
const PUSHED = file(BEFORE.patch?.replace('high = 4', 'high = 9') ?? '')

/** What the library draws, one after the other in the same place. */
async function drawnOf(diffs: ReturnType<typeof parsePatch>[]) {
  await preloadHighlighter({ themes: [FILE_DIFF_THEME], langs: ['typescript'] })
  const renderer = new DiffHunksRenderer({ theme: FILE_DIFF_THEME })
  return diffs.map((diff) => {
    // As its own component does before it draws one.
    diff.cacheKey ??= diff.name
    return JSON.stringify(renderer.renderDiff(diff))
  })
}

it('draws a file anew once its whitespace is hidden, and after a push', async () => {
  const shown = [
    parsePatch(BEFORE),
    parsePatch(BEFORE, true),
    parsePatch(PUSHED),
  ]
  const inPlace = await drawnOf(shown)
  const alone = await Promise.all(
    [parsePatch(BEFORE), parsePatch(BEFORE, true), parsePatch(PUSHED)].map(
      async (diff) => (await drawnOf([diff]))[0],
    ),
  )
  expect(inPlace).toEqual(alone)
  expect(new Set(inPlace).size).toBe(3)
})
