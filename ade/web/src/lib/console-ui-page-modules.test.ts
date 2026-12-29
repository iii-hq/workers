import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import {
  buildWorkerUi,
  sharedModuleProblems,
  stampPageModules,
} from '@iii-dev/console-ui/build-worker-ui'
import { afterEach, describe, expect, it, vi } from 'vitest'

const bundle = (entryPoint: string, modules: Record<string, number>) => ({
  bytes: 0,
  imports: [],
  exports: [],
  entryPoint,
  inputs: Object.fromEntries(
    Object.entries(modules).map(([file, bytesInOutput]) => [
      file,
      { bytesInOutput },
    ]),
  ),
})

const pnpm = '../../node_modules/.pnpm/zod@4.4.3/node_modules/zod/v4'
const outputs = {
  'dist/page.js': bundle('page.tsx', {
    'page.tsx': 10,
    'src/rpc.ts': 10,
    [`${pnpm}/core.js`]: 10,
    '../../packages/console-ui/format.mjs': 10,
    'src/index.ts': 0,
  }),
  'dist/page-body.js': bundle('page-body.tsx', {
    'src/page.tsx': 10,
    'src/rpc.ts': 10,
    [`${pnpm}/api.js`]: 10,
    '../../packages/console-ui/format.mjs': 10,
    'src/index.ts': 0,
  }),
}

describe('sharedModuleProblems', () => {
  const problemsOf = (
    pageModules: Record<string, string[]>,
    more: Record<string, ReturnType<typeof bundle>> = {},
  ) =>
    sharedModuleProblems(
      [
        ['dist/page.js', 'load("demo/page-body.js")'],
        ['dist/page-body.js', ''],
        ['dist/settings.js', 'the form'],
      ],
      { scope: 'demo', outputs: { ...outputs, ...more }, pageModules },
    )

  it('accepts what is listed, by file or by package', () => {
    const pageModules = { 'page-body.tsx': ['src/rpc.ts', 'zod'] }
    expect(problemsOf(pageModules)).toEqual([])
  })

  it('names what is not listed, and nothing that is harmless', () => {
    const [problem, ...rest] = problemsOf({ 'page-body.tsx': ['zod'] })
    expect(rest).toEqual([])
    expect(problem).toContain('dist/page.js and dist/page-body.js both contain')
    expect(problem.match(/^ {2}\S+$/gm)).toEqual(['  src/rpc.ts'])
  })

  it('names an entry that the build does not have', () => {
    expect(problemsOf({ 'gone.tsx': [] })).toEqual([
      expect.stringContaining('gone.tsx'),
    ])
  })

  it('leaves alone a script that does not load the page', () => {
    const pageModules = { 'page-body.tsx': ['src/rpc.ts', 'zod'] }
    const settings = bundle('settings.tsx', { 'src/page.tsx': 10 })
    expect(problemsOf(pageModules, { 'dist/settings.js': settings })).toEqual(
      [],
    )
  })

  it('compares two bodies, whoever loads them', () => {
    const problems = problemsOf(
      { 'page-body.tsx': ['src/rpc.ts', 'zod'], 'other.tsx': [] },
      { 'dist/other.js': bundle('other.tsx', { 'src/page.tsx': 10 }) },
    )
    expect(problems).toEqual([
      expect.stringContaining('dist/other.js and dist/page-body.js'),
      expect.stringContaining('dist/page-body.js and dist/other.js'),
    ])
  })
})

describe('stampPageModules', () => {
  const options = {
    scope: 'demo',
    outputs,
    pageModules: { 'page-body.tsx': [] },
  }
  const stamp = (page: string, body: string) =>
    stampPageModules(
      [
        ['dist/page.js', page],
        ['dist/page-body.js', body],
      ],
      options,
    )
  const page = 'load("demo/page-body.js")\n'

  it('changes the script when only the body changed', () => {
    const [[file, first]] = stamp(page, 'one').stamped
    expect(file).toBe('dist/page.js')
    expect(first.startsWith(page)).toBe(true)
    expect(stamp(page, 'two').stamped[0][1]).not.toBe(first)
    // Same body, same bytes: also when the script carries a stamp already.
    expect(stamp(first, 'one').stamped[0][1]).toBe(first)
  })

  it('reports a body that no script loads', () => {
    expect(stamp('load("demo/pagebody.js")', 'one')).toEqual({
      stamped: [],
      problems: [expect.stringContaining('demo/page-body.js')],
    })
  })
})

describe('a body that only another body loads', () => {
  it('is refused: its change would reach no open tab', () => {
    const { problems } = stampPageModules(
      [
        ['dist/page.js', 'load("demo/page-body.js")'],
        ['dist/page-body.js', 'load("demo/inner.js")'],
        ['dist/inner.js', ''],
      ],
      {
        scope: 'demo',
        outputs: { ...outputs, 'dist/inner.js': bundle('inner.tsx', {}) },
        pageModules: { 'page-body.tsx': [], 'inner.tsx': [] },
      },
    )
    expect(problems).toEqual([
      expect.stringContaining('no script loads demo/inner.js'),
    ])
  })
})

describe('buildWorkerUi with a page module', () => {
  let root = ''
  afterEach(() => {
    vi.restoreAllMocks()
    rmSync(root, { recursive: true, force: true })
  })

  it('builds the body beside the script, and fails when it slides back', async () => {
    root = mkdtempSync(join(tmpdir(), 'page-modules-'))
    mkdirSync(join(root, 'src'))
    const write = (file: string, text: string) =>
      writeFileSync(join(root, file), text)
    write('styles.css', '[data-iii-ui="demo"] p { margin: 0 }')
    write('src/page.ts', 'export const Page = () => "the body"')
    write('page-body.tsx', 'export { Page as default } from "./src/page"')
    write('page.tsx', 'export default (host) => host.load("demo/page-body.js")')
    const pageModules = { 'page-body.tsx': [] }
    const build = (listed: Record<string, string[]>) =>
      buildWorkerUi({
        scope: 'demo',
        root,
        watch: false,
        lint: false,
        pageModules: listed,
      })

    await build(pageModules)
    const script = readFileSync(join(root, 'dist/page.js'), 'utf8')
    expect(script).not.toContain('the body')
    expect(script).toMatch(/\n\/\/ page module demo\/page-body\.js \w{16}\n$/)
    expect(readFileSync(join(root, 'dist/page-body.js'), 'utf8')).toContain(
      'the body',
    )

    write(
      'page.tsx',
      'import { Page } from "./src/page"\nexport default (host) => host.load("demo/page-body.js", Page())',
    )
    const exit = vi
      .spyOn(process, 'exit')
      .mockImplementation(() => undefined as never)
    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    await build(pageModules)
    expect(exit).toHaveBeenCalledWith(1)
    expect(error.mock.calls.flat().join('\n')).toContain('src/page.ts')
  })
})
