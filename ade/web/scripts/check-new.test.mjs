import { spawnSync } from 'node:child_process'
import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it } from 'vitest'
import {
  added,
  annotation,
  likely,
  linters,
  touchedLines,
} from './check-new.mjs'

const found = (file, rule, times = 1) => Array(times).fill({ file, rule })
const names = (more) =>
  more.map(({ findings: [{ file, rule }], before }) => [file, rule, before])

it('names what there is more of, per file and rule', () => {
  const before = [...found('a.ts', 'x', 2), ...found('b.ts', 'x')]
  expect(added(before, before)).toEqual([])
  expect(added(before, found('a.ts', 'x'))).toEqual([])
  expect(names(added(before, found('a.ts', 'x', 3)))).toEqual([
    ['a.ts', 'x', 2],
  ])
  // One less somewhere else doesn't make up for it.
  expect(names(added(before, found('b.ts', 'x', 2)))).toEqual([
    ['b.ts', 'x', 1],
  ])
  expect(names(added(before, found('a.ts', 'y')))).toEqual([['a.ts', 'y', 0]])
})

it('follows a file that moved', () => {
  const before = found('old.ts', 'x', 2)
  const after = found('new.ts', 'x', 2)
  expect(added(before, after)).toHaveLength(1)
  expect(added(before, after, new Map([['old.ts', 'new.ts']]))).toEqual([])
})

it('names what is on the lines a change touches, else all', () => {
  const touched = touchedLines(
    [
      'diff --git a/src/a.ts b/src/a.ts',
      '--- a/src/a.ts',
      '+++ b/src/a.ts',
      '@@ -3 +3,2 @@ function a() {',
      '-old',
      '+new',
      '+newer',
      '@@ -9,2 +10,0 @@',
      '-gone',
      '-gone',
      '@@ -20 +19 @@',
      '-x',
      '+y',
      'diff --git a/src/b c.ts b/src/b c.ts',
      '--- /dev/null',
      '+++ b/src/b c.ts\t',
      '@@ -0,0 +1 @@',
      '+z',
    ].join('\n'),
  )
  expect([...touched]).toEqual([
    [
      'src/a.ts',
      [
        [3, 4],
        [19, 19],
      ],
    ],
    ['src/b c.ts', [[1, 1]]],
  ])
  const at = (...lines) => lines.map((line) => ({ line }))
  const lines = touched.get('src/a.ts')
  expect(likely(at(1, 4, 10, 19), lines)).toEqual(at(4, 19))
  expect(likely(at(1, 10), lines)).toEqual(at(1, 10))
  expect(likely(at(1))).toEqual(at(1))
})

it('writes a message of several lines as one annotation', () => {
  expect(
    annotation('warning', { file: 'src/a:b,c.ts', line: 0 }, '100%\nsure'),
  ).toBe('::warning file=ade/web/src/a%3Ab%2Cc.ts,line=1::100%25%0Asure')
})

it('never fails with --warn', { timeout: 60_000 }, () => {
  const script = join(import.meta.dirname, 'check-new.mjs')
  const run = (...args) =>
    spawnSync(process.execPath, [script, '--base', 'no-such-commit', ...args], {
      encoding: 'utf8',
      env: { ...process.env, GITHUB_ACTIONS: 'true' },
    })
  expect(run()).toMatchObject({
    status: 1,
    stdout: expect.stringContaining('::error::'),
  })
  expect(run('--warn')).toMatchObject({
    status: 0,
    stdout: expect.stringContaining('::warning::'),
  })
})

/* An update that changes a linter's report must not turn the check into one
   that finds nothing. */
it('reads the reports of the linters that are installed', {
  timeout: 60_000,
}, () => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'linters-')))
  try {
    writeFileSync(join(dir, 'a.js'), 'debugger;\n')
    expect(linters.biome(dir)).toMatchObject([
      { file: 'a.js', line: 1, rule: 'lint/suspicious/noDebugger' },
    ])
    mkdirSync(join(dir, 'src'))
    writeFileSync(
      join(dir, 'src/a.tsx'),
      'export const a = <span title="x" />\n',
    )
    expect(linters.rules(dir)).toMatchObject([
      { file: 'src/a.tsx', line: 1, rule: 'console/no-native-tooltip' },
    ])
  } finally {
    rmSync(dir, { recursive: true })
  }
})
