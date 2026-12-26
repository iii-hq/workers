/** `dropUnusedTypes`: a bundle has the tables of its own components, says the same with them, and none is made by a name. */
import { createHash } from 'node:crypto'
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterAll, describe, expect, it } from 'vitest'
import catalog from '../catalog.json'
import { type BuildOptions, buildNativeUi } from '../src/build.mjs'
import { createTestHost } from '../src/testing/index.mjs'
import { tiedSources } from '../src/unused-types.mjs'
import { pkg } from './helpers'

const dir = mkdtempSync(join(tmpdir(), 'native-ui-types-'))
afterAll(() => rmSync(dir, { recursive: true, force: true }))
const quiet = { info() {}, warn() {}, error() {} }
const all = catalog.types.map((t) => t.name)

async function built(entry: string, options: Partial<BuildOptions> = {}) {
  const outfile = join(
    dir,
    `${createHash('sha256')
      .update(entry + JSON.stringify(options))
      .digest('hex')}.js`,
  )
  const r = await buildNativeUi({ entry, outfile, ns: 'demo', log: quiet, ...options, watch: false })
  return { ...r, source: readFileSync(outfile, 'utf8') }
}
const both = async (entry: string, more: Partial<BuildOptions> = {}) => [
  await built(entry, more),
  await built(entry, { ...more, dropUnusedTypes: true }),
]
/** The components whose tables are in a bundle: each has its tag and its props side by side. */
const tables = (source: string): string[] => {
  const tags = new Set([...source.matchAll(/\{tag:(\d+),props:/g)].map(([, tag]) => Number(tag)))
  return catalog.types.filter((t) => tags.has(t.tag)).map((t) => t.name)
}
const file = (name: string, source: string) => {
  const path = join(dir, name)
  writeFileSync(path, source)
  return path
}
/** Where in the bundle it was says nothing: each build gives its own short names. */
const said = (logs: unknown) => JSON.stringify(logs).replace(/at \S+ \(native\.js[^)]*\)/g, 'at')
const fixture = (name: string) => join(pkg, 'test/fixtures', name)

describe('dropUnusedTypes', () => {
  it('knows a component by its name in the catalogue, whatever a new catalogue makes it with', async () => {
    const src = join(pkg, 'src')
    const made = "make<DividerProps>('Divider')"
    const read = async (path: string) => {
      const source = readFileSync(path, 'utf8')
      if (!path.endsWith('components.tsx')) return source
      expect(source).toContain(made)
      return source.replace(made, "another<DividerProps>('Divider', 'text')")
    }
    const sources = await tiedSources(src, read)
    expect(sources.get(join(src, 'components.tsx'))).toMatch(
      /another<DividerProps>\(\/\* @__PURE__ \*\/ tie\("Divider",\{.*\}\), 'text'\)/,
    )
  })

  it('leaves every bundle as it was unless it is asked for', async () => {
    const [usual] = await both(fixture('tree.tsx'))
    expect((await built(fixture('tree.tsx'), { dropUnusedTypes: false })).sha256).toBe(usual.sha256)
    expect(tables(usual.source)).toEqual(all)
  })

  it('keeps the tables of what the app has, and no other', async () => {
    const entry = file(
      'some.tsx',
      `import { Button, Chart, createSignal, defineApp, Gauge, List, Page, Switch as Toggle, Treemap, Video } from '@iii-dev/native-ui'
      const KINDS = { chart: Chart, gauge: Gauge }
      const [kind, setKind] = createSignal('chart')
      const Nobody = () => <Treemap />
      defineApp({ catalog: 6, pages: { root: () => {
        const Kind = KINDS[kind()]
        return <Page title="Some"><Kind /><Toggle checked /><Button onPress={() => setKind('gauge')}>Next</Button></Page>
      } } })`,
    )
    for (const more of [{}, { shortChildren: true, dropTestTags: true }, { minify: true, smoke: false }]) {
      const [usual, small] = await both(entry, more)
      expect(tables(small.source)).toEqual(['Button', 'Switch', 'Chart', 'Gauge', 'Page'])
      expect(usual.bytes - small.bytes).toBeGreaterThan(4000)
      expect(small.source).not.toMatch(/Treemap|HtmlView|expandable/)
    }
  })

  it('has every component that is there under a name the app works out, with its table as it was', async () => {
    const [usual, small] = await both(fixture('every-type.tsx'))
    expect(tables(small.source)).toEqual(all)
    const hosts = [usual, small].map(({ source }) => createTestHost({ bundle: source, ns: 'demo' }))
    const [a, b] = await Promise.all(hosts)
    for (const name of all) {
      const made = []
      for (const host of [a, b]) {
        const page = await host.mount('one', { name })
        made.push(host.find('made'))
        await host.unmount(page)
      }
      expect(made[0].type).toBe(name)
      expect(made[1]).toEqual(made[0])
    }
    expect([b.errors, b.exceptions, b.violations, b.logs]).toEqual([a.errors, a.exceptions, a.violations, a.logs])
  })

  const apps = (at: string) => readdirSync(join(pkg, at)).map((name) => join(pkg, at, name))
  it.each(
    [...apps('conformance/apps'), ...apps('test/fixtures')].filter((f) => f.endsWith('.tsx')),
  )('sends the host the same, and warns of the same: %s', async (entry) => {
    const seen = []
    for (const { source } of await both(entry, { smoke: false })) {
      const host = await createTestHost({ bundle: source, ns: 'demo' })
      for (const { name } of host.ready.pages) await host.mount(name, {}).catch(() => undefined)
      await host.tick(300).catch(() => undefined)
      seen.push([host.ready, host.tree(), said(host.logs), host.errors.map((e) => e.message), host.violations])
      host.dispose()
    }
    expect(seen[1]).toEqual(seen[0])
  })

  describe('a component that is made by its name', () => {
    const page = (body: string, head = '') =>
      `import { defineApp, Text } from '@iii-dev/native-ui'
${head}
defineApp({ pages: { root: () => <Text>One</Text>, other: () => ${body} } })\n`
    const R = "'@iii-dev/native-ui/renderer'"
    const helper = (name: string, source: string) => {
      file(name, source)
      return `import { make } from './${name.replace(/\.\w+$/, '')}'`
    }
    it.each<[string, string, RegExp]>([
      ['a small letter', page('<video />'), /video is made by its name \(\S+app-0\.tsx/],
      [
        'its name',
        page("createElement('Video')", `import { createElement } from ${R}`),
        /Video is made by its name \(\S+:3\)/,
      ],
      [
        'another word for it',
        page("e('Video')", `import { createElement as e } from ${R}`),
        /Video is made by its name/,
      ],
      [
        'its name in parts',
        page("createElement('Vid' + 'eo')", `import { createElement } from ${R}`),
        /Video is made by its name/,
      ],
      [
        'a name that comes later',
        page('createElement(iii.env.platform)', `import { createElement } from ${R}`),
        /createElement\(iii\.env\.platform\) makes a component by a name that the build can't see/,
      ],
      [
        'the module as a whole',
        page("R.createElement('Video')", `import * as R from ${R}`),
        /Video is made by its name/,
      ],
      [
        'any of the module',
        page("R[iii.env.platform]('Video')", `import * as R from ${R}`),
        /R\[iii\.env\.platform\] makes a component/,
      ],
      [
        'the module handed on',
        page('make(R)', `import * as R from ${R}\nconst make = (r) => r.createElement('Video')`),
        /make\(R\) makes a component/,
      ],
      [
        'the function handed on',
        page('make(createElement)', `import { createElement } from ${R}\nconst make = (f) => f('Video')`),
        /createElement makes a component/,
      ],
      [
        'a file that isn’t JSX',
        page(
          "make('Video')",
          helper(
            'make.ts',
            `import { createElement } from ${R}\nexport const make = (name: string) => createElement(name)\n`,
          ),
        ),
        /createElement\(name\) makes a component .*make\.ts:2/,
      ],
      [
        'plain JavaScript',
        page(
          'make()',
          helper('plain.js', `import { createElement } from ${R}\nexport const make = () => createElement('Video')\n`),
        ),
        /Video is made by its name .*plain\.js:2/,
      ],
      [
        'a file that hands it on',
        page("make('Video')", helper('on.ts', `export { createElement as make } from ${R}\n`)),
        /createElement makes a component .*on\.ts/,
      ],
      [
        'a file that hands on all of it',
        page("make('Video')", helper('all.ts', `export * from ${R}\nexport const make = 1\n`)),
        /export \* makes a component .*all\.ts/,
      ],
      [
        'a file that is read later',
        page('later()', `const later = () => import(${R})`),
        /import\('@iii-dev\/native-ui\/renderer'\) makes a component/,
      ],
    ])('stops the build, with its name, although no page of the test opens it: %s', async (_, source, why) => {
      const entry = file('app-0.tsx', source)
      const outfile = join(dir, 'never.js')
      await expect(buildNativeUi({ entry, outfile, ns: 'demo', log: quiet, dropUnusedTypes: true })).rejects.toThrow(
        why,
      )
      expect(readdirSync(dir)).not.toContain('never.js')
    })

    it('is nothing the usual build looks at, nor what else the renderer gives', async () => {
      const usual = file('app-1.tsx', page("createElement('Video')", `import { createElement } from ${R}`))
      expect(tables((await built(usual)).source)).toEqual(all)
      const entry = file(
        'app-2.tsx',
        page(
          '<Text>{untrack(() => one())}</Text>',
          `import { memo as one$, mergeProps } from ${R}\nimport type { createElement } from ${R}\nimport { untrack } from '@iii-dev/native-ui'\nconst one = () => one$(() => 'createElement')() + Object.keys(mergeProps({}))`,
        ),
      )
      expect(tables((await built(entry, { dropUnusedTypes: true })).source)).toEqual(['Text'])
    })
  })
})
