import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs'
import { createRequire, SourceMap } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'
import { afterAll, afterEach, beforeAll, expect, it, vi } from 'vitest'

/** `buildWorkerUi({ reactCompiler })`, on a small worker page of its own. */
const consoleUi = fileURLToPath(
  new URL('../../../../packages/console-ui/', import.meta.url),
)
const vendor = fileURLToPath(new URL('../../public/vendor/', import.meta.url))
// The build's own esbuild; neither has types here.
const esbuild = createRequire(join(consoleUi, 'package.json'))('esbuild')
const { JSDOM } = createRequire(import.meta.url)('jsdom')

const PAGE = `import { formatRelative } from '@iii-dev/console-ui/format'
import { LiveText } from '@iii-dev/console-ui/hooks'
import { useDouble } from './use-double'

function Row({ name }: { name: string }) {
  window.drawn.push(name)
  return <i>{name}</i>
}

export default function Page({ n, at }: { n: number; at: number }) {
  const double = useDouble(n)
  return (
    <p>
      <u>{double.value}</u>
      <Row name="row" />
      <b>{formatRelative(at)}</b>
      <s>
        <LiveText read={() => formatRelative(at)} />
      </s>
    </p>
  )
}
`
const HOOK = `import { useState } from 'react'

export const useDouble = (n: number) => {
  const [by] = useState(2)
  return { value: n * by }
}
`
/** A ref written while drawing: the compiler leaves the component out. */
const LEFT_OUT = `import { useRef } from 'react'

export default function Latest({ value }: { value: string }) {
  const latest = useRef(value)
  latest.current = value
  return <p>{value}</p>
}
`

let root = ''
beforeAll(() => {
  root = mkdtempSync(join(tmpdir(), 'worker-ui-'))
  mkdirSync(join(root, 'node_modules/@iii-dev'), { recursive: true })
  symlinkSync(consoleUi, join(root, 'node_modules/@iii-dev/console-ui'))
  writeFileSync(join(root, 'page.tsx'), PAGE)
  writeFileSync(join(root, 'use-double.ts'), HOOK)
  writeFileSync(join(root, 'left-out.tsx'), LEFT_OUT)
  writeFileSync(
    join(root, 'other.tsx'),
    'export default ({ a }: { a: string }) => <p>{a}</p>\n',
  )
  writeFileSync(join(root, 'shape.ts'), 'export type Shape = { a: string }\n')
  writeFileSync(
    join(root, 'types.tsx'),
    "import { Shape } from './shape'\nexport { Shape }\nexport default function Named({ a }: Shape) {\n  return <p>{a}</p>\n}\n",
  )
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  vi.spyOn(console, 'error').mockImplementation(() => {})
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
afterAll(() => {
  vi.restoreAllMocks()
  rmSync(root, { recursive: true, force: true })
})

const build = (
  outdir: string,
  options: Partial<Parameters<typeof buildWorkerUi>[0]> = {},
) =>
  buildWorkerUi({
    scope: 'demo',
    root,
    outdir,
    entryPoints: ['page.tsx'],
    watch: false,
    lint: false,
    ...options,
  })
const output = (file: string) => readFileSync(join(root, file), 'utf8')

it('changes nothing while it is off', async () => {
  await build('off')
  await esbuild.build({
    entryPoints: ['page.tsx'],
    outdir: 'plain',
    absWorkingDir: root,
    bundle: true,
    format: 'esm',
    jsx: 'automatic',
    minify: true,
    external: ['react', 'react/jsx-runtime'],
  })
  expect(output('off/page.js')).toBe(output('plain/page.js'))
  expect(output('off/page.js')).not.toContain('useMemoCache')
})

it("caches with the console's own React, and live text moves on", async () => {
  await build('on', { reactCompiler: true })
  const code = output('on/page.js')
  expect(code).toContain('useMemoCache')
  expect(code).not.toContain('compiler-runtime')

  // Load it the way a console does: the bare imports are the vendor shims.
  const loaded = await esbuild.build({
    entryPoints: [join(root, 'on/page.js')],
    bundle: true,
    write: false,
    format: 'iife',
    globalName: 'page',
    alias: {
      react: join(vendor, 'react.js'),
      'react/jsx-runtime': join(vendor, 'jsx-runtime.js'),
    },
  })
  const { window } = new JSDOM('<main></main>')
  vi.stubGlobal('window', window)
  vi.stubGlobal('document', window.document)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ now: 1_800_000_000_000 })
  const React = await import('react')
  const JsxRuntime = await import('react/jsx-runtime')
  const { createRoot } = await import('react-dom/client')
  const drawn: string[] = []
  Object.assign(window, { __III_CONSOLE__: { React, JsxRuntime }, drawn })
  const Page = new Function(`${loaded.outputFiles[0].text}; return page`)()
    .default as React.ComponentType<{ n: number; at: number }>

  const at = Date.now()
  const host = window.document.querySelector('main') as HTMLElement
  const text = (tag: string) => host.querySelector(tag)?.textContent
  const reactRoot = createRoot(host)
  const show = (n: number) =>
    React.act(() => reactRoot.render(React.createElement(Page, { n, at })))
  show(1)
  expect([text('u'), text('b'), text('s')]).toEqual([
    '2',
    'just now',
    'just now',
  ])

  React.act(() => vi.advanceTimersByTime(5 * 60_000))
  show(2)
  expect(text('u')).toBe('4')
  // Read while drawing, the age stands still; the live one doesn't.
  expect(text('b')).toBe('just now')
  expect(text('s')).toBe('5m')
  expect(drawn).toEqual(['row'])
  React.act(() => reactRoot.unmount())
})

it('fails when more is left out than the worker recorded', async () => {
  const exit = vi.spyOn(process, 'exit').mockImplementation((code) => {
    throw new Error(`exit ${code}`)
  })
  const page = { entryPoints: ['left-out.tsx'] }
  await build('known', { ...page, reactCompiler: { leftOut: 1 } })
  expect(exit).not.toHaveBeenCalled()
  await expect(
    build('grown', { ...page, reactCompiler: { leftOut: 0 } }),
  ).rejects.toThrow('exit 1')
  expect(vi.mocked(console.error).mock.lastCall?.[0]).toMatch(
    /left-out\.tsx[\s\S]*1 place\(s\) left out, 0 known/,
  )
  exit.mockRestore()
})

it('fails when it is on and compiled nothing', async () => {
  const exit = vi.spyOn(process, 'exit').mockImplementation((code) => {
    throw new Error(`exit ${code}`)
  })
  await expect(
    build('nothing', { reactCompiler: { files: ['src/moved'] } }),
  ).rejects.toThrow('exit 1')
  expect(vi.mocked(console.error).mock.lastCall?.[0]).toContain(
    'no file was compiled',
  )
  exit.mockRestore()
})

it('compiles only the files it is given', async () => {
  const entryPoints = ['page.tsx', 'other.tsx']
  await build('some', { entryPoints, reactCompiler: { files: ['page.tsx'] } })
  expect(output('some/page.js')).toContain('useMemoCache')
  expect(output('some/other.js')).not.toContain('useMemoCache')
})

it('lets go of a type that is exported again without `type`', async () => {
  await build('types', { entryPoints: ['types.tsx'], reactCompiler: true })
  expect(output('types/types.js')).toContain('useMemoCache')
})

it('a watch maps compiled code back to the source', async () => {
  const watch = await build('watch', { watch: true, reactCompiler: true })
  if (!('rebuild' in watch)) throw new Error('not a watch')
  await watch.rebuild()
  await watch.dispose()
  const code = output('watch/page.js')
  const map = new SourceMap(
    JSON.parse(
      Buffer.from(code.split('base64,').at(-1) as string, 'base64').toString(),
    ),
  )
  const lines = code.split('\n')
  const line = lines.findIndex((l) => l.includes('window.drawn.push'))
  const found = map.findEntry(line, lines[line].indexOf('window.drawn'))
  expect(found).toMatchObject({
    originalSource: expect.stringMatching(/page\.tsx$/),
    originalLine: PAGE.split('\n').findIndex((l) => l.includes('drawn.push')),
  })
})
