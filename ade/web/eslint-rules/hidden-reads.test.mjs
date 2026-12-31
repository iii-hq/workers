import {
  mkdtempSync,
  realpathSync,
  rmSync,
  utimesSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { parseForESLint } from '@typescript-eslint/parser'
import { Linter } from 'eslint'
import { afterAll, beforeEach, expect, it } from 'vitest'
import { hiddenReads } from './hidden-reads.mjs'

/** Following calls from file to file, in a folder of its own. */
const src = realpathSync(mkdtempSync(join(tmpdir(), 'reads-')))
afterAll(() => rmSync(src, { recursive: true }))
let reads
let written = 0
beforeEach(() => {
  reads = hiddenReads(src)
})
const write = (name, code) => {
  const path = join(src, name)
  writeFileSync(path, code)
  // Saved twice within a tick of the clock is still saved twice.
  utimesSync(path, 1, ++written)
}
/** What calling `f` from './helper' reads. */
function readsOfF() {
  const code = "import { f } from './helper'\nf()"
  let what
  new Linter({ cwd: src }).verify(
    code,
    {
      files: ['**/*.ts'],
      languageOptions: { parser: { parseForESLint } },
      plugins: {
        t: {
          rules: {
            r: {
              create: ({ filename, sourceCode }) => {
                reads.enter(filename, sourceCode.ast, sourceCode.scopeManager)
                return {
                  CallExpression: (node) => {
                    what = reads.read(node)
                  },
                }
              },
            },
          },
        },
      },
      rules: { 't/r': 'error' },
    },
    { filename: join(src, 'card.ts') },
  )
  return what
}

it('follows index files, renamed exports and `export *`', () => {
  write('low.ts', 'const g = () => Date.now()\nexport { g as f }')
  write('mid.ts', "export * from './low'")
  write('helper.ts', "export { f } from './mid'")
  expect(readsOfF()).toBe('the clock')
})

it('reads a helper again once it was saved', () => {
  write('low.ts', 'export const g = () => 1')
  write('helper.ts', "import { g } from './low'\nexport const f = () => g()")
  expect(readsOfF()).toBe(null)
  write('low.ts', 'export const g = () => Date.now()')
  expect(readsOfF()).toBe('the clock')
  write('low.ts', 'export const g = () => 1')
  expect(readsOfF()).toBe(null)
})

it('goes on when a helper is missing or half typed', () => {
  write('helper.ts', 'export const f = (')
  expect(readsOfF()).toBe(null)
  rmSync(join(src, 'helper.ts'))
  expect(readsOfF()).toBe(null)
})

it('ends when files export each other', () => {
  write('low.ts', "export * from './helper'\nexport const g = wrap()")
  write('helper.ts', "export * from './low'")
  expect(readsOfF()).toBe(null)
})

it('ends when a default calls its own function', () => {
  write('helper.ts', 'export const f = (a = f()) => a')
  expect(readsOfF()).toBe(null)
})
