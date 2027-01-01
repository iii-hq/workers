/** The functions the pages ask for are the worker's own: one renamed in main.rs would be a page that never fills. */
import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'

const read = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8')

it('asks only for what this worker registers', () => {
  const main = read('../../src/main.rs')
  const asked = [...read('../src/api.ts').matchAll(/\bcall(?:<[\s\S]*?>)?\(\s*'(\w+)'/g)].map((m) => m[1])
  expect(asked.length).toBe(14)
  for (const fn of asked) expect(main, fn).toContain(`"storage::${fn}"`)
})
