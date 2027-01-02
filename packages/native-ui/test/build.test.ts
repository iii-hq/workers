import { createHash } from 'node:crypto'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterAll, describe, expect, it } from 'vitest'
import { type BuildOptions, buildNativeUi } from '../src/build.mjs'
import { createTestHost, type TestHost } from '../src/testing/index.mjs'
import { pkg } from './helpers'

const dir = mkdtempSync(join(tmpdir(), 'native-ui-build-'))
afterAll(() => rmSync(dir, { recursive: true, force: true }))

const write = (name: string, source: string) => {
  const file = join(dir, name)
  writeFileSync(file, source)
  return file
}

describe('buildNativeUi', () => {
  it('writes an IIFE bundle with its hash, after the smoke run', async () => {
    const outfile = join(dir, 'counter.js')
    const r = await buildNativeUi({ entry: join(pkg, 'conformance/apps/counter.tsx'), outfile, ns: 'demo' })
    const source = readFileSync(outfile, 'utf8')
    expect(r.outfile).toBe(outfile)
    expect(r.bytes).toBe(Buffer.byteLength(source))
    expect(r.sha256).toBe(createHash('sha256').update(source).digest('hex'))
    expect(r.ready?.pages).toEqual([{ name: 'root', modal: false, fullScreen: false }])
    expect(r.warnings).toEqual([])
    expect(source).toMatch(/^("use strict";)?\(\(\)=>\{/)
    expect(source).not.toMatch(/\bimport\b|\brequire\(/)
    expect(r.bytes).toBeLessThan(64 * 1024)
    // No defineWidget, no widget code: the declaration checks and the icon list stay out.
    expect(source).not.toContain('kebab-case Lucide name')
    expect(source).not.toContain('"trending-up"')
  })

  it('refuses a bad namespace', async () => {
    await expect(buildNativeUi({ entry: 'x.tsx', outfile: join(dir, 'x.js'), ns: 'Bad NS' })).rejects.toThrow(
      /ns must match/,
    )
  })

  it('does not write a bundle that fails the smoke run', async () => {
    const entry = write(
      'no-root.tsx',
      "import { defineApp, Text } from '@iii-dev/native-ui'\ndefineApp({ pages: { main: () => <Text>hi</Text> } })\n",
    )
    const outfile = join(dir, 'no-root.js')
    await expect(buildNativeUi({ entry, outfile, ns: 'demo' })).rejects.toThrow(/root/)
    expect(existsSync(outfile)).toBe(false)
  })

  const big = (kib: number) =>
    `import { defineApp, Text } from '@iii-dev/native-ui'\nconst blob = ${JSON.stringify('x'.repeat(kib * 1024))}\ndefineApp({ pages: { root: () => <Text>{blob.slice(0, 3)}</Text> } })\n`
  it('fails above limits.bundleFailBytes and warns above limits.bundleWarnBytes', async () => {
    const warn = await buildNativeUi({
      entry: write('warn.tsx', big(160)),
      outfile: join(dir, 'warn.js'),
      ns: 'demo',
      log: { info() {}, warn() {}, error() {} },
    })
    expect(warn.warnings[0]).toMatch(/above 128\.0 KiB/)
    await expect(
      buildNativeUi({ entry: write('fail.tsx', big(300)), outfile: join(dir, 'fail.js'), ns: 'demo' }),
    ).rejects.toThrow(/above the 256\.0 KiB limit/)
    expect(existsSync(join(dir, 'fail.js'))).toBe(false)
  })

  it('lets a bigger app ask for its own limit, says how far over the usual one it is, and still has an end', async () => {
    const quiet = { info() {}, warn() {}, error() {} }
    const outfile = join(dir, 'bigger.js')
    const build = (kib: number, failBytes: number) =>
      buildNativeUi({ entry: write('bigger.tsx', big(kib)), outfile, ns: 'demo', failBytes, log: quiet })
    const r = await build(300, 384 * 1024)
    expect(r.bytes).toBeGreaterThan(300 * 1024)
    expect(existsSync(outfile)).toBe(true)
    const over = ((r.bytes - 256 * 1024) / 1024).toFixed(1)
    expect(r.warnings).toEqual([
      expect.stringMatching(/above 128\.0 KiB/),
      expect.stringContaining(`${over} KiB over the usual 256.0 KiB limit; this app's own is 384.0 KiB`),
    ])
    await expect(build(400, 384 * 1024)).rejects.toThrow(/above the 384\.0 KiB limit \(the build's failBytes\)/)
    // Under the usual limit there is nothing to say of it.
    expect((await build(160, 384 * 1024)).warnings).toHaveLength(1)
  })

  it('refuses a limit above what the iii app takes, before it builds', async () => {
    const outfile = join(dir, 'never.js')
    const build = (failBytes: number) => buildNativeUi({ entry: 'no-such-file.tsx', outfile, ns: 'demo', failBytes })
    await expect(build(1024 * 1024 + 1)).rejects.toThrow(/above the 1024\.0 KiB the iii app takes/)
    await expect(build(0)).rejects.toThrow(/failBytes must be a whole number of bytes above 0/)
    // The most it takes is a limit like another: here only the entry is missing.
    await expect(build(1024 * 1024)).rejects.toThrow(/no-such-file/)
  })

  describe('dropTestTags', () => {
    const SHOWN = ['page', 'row-0', 'shown', 'renamed', 'handed-to-text']
    const TOUCHED = [
      'pressed',
      'spread',
      'handed-to-scroll',
      'scroll',
      'list',
      'field',
      'picture',
      'button',
      'own-card',
      'handed-by-spread',
      'handed-with-press',
    ]
    const built = async (name: string, options: Partial<BuildOptions> = {}) => {
      const outfile = join(dir, name)
      const entry = join(pkg, 'test/fixtures/tags.tsx')
      const r = await buildNativeUi({ entry, outfile, ns: 'demo', ...options, watch: false })
      const host = await createTestHost({ bundle: readFileSync(outfile, 'utf8'), ns: 'demo' })
      await host.mount('root')
      return { ...r, host }
    }
    const found = (host: TestHost, tags: string[]) => tags.filter((t) => host.findAll(t).length > 0)

    it('leaves every tag where it is unless it is asked for', async () => {
      const usual = await built('tags.js')
      expect(found(usual.host, [...SHOWN, ...TOUCHED])).toEqual([...SHOWN, ...TOUCHED])
      expect((await built('tags-off.js', { dropTestTags: false })).sha256).toBe(usual.sha256)
    })

    it('takes them off what only shows something, and off nothing a person touches', async () => {
      const usual = await built('tags.js')
      const small = await built('tags-small.js', { dropTestTags: true })
      expect(small.bytes).toBeLessThan(usual.bytes)
      expect(found(small.host, SHOWN)).toEqual([])
      expect(found(small.host, TOUCHED)).toEqual(TOUCHED)
    })

    it('takes them off the app’s own components it is told of too, but for one that is pressed', async () => {
      const small = await built('tags-small.js', { dropTestTags: true })
      const own = await built('tags-own.js', { dropTestTags: ['Quiet', 'Card', 'Scroll'] })
      expect(own.bytes).toBeLessThan(small.bytes)
      expect(found(own.host, SHOWN)).toEqual([])
      // The SDK's own Scroll is what it is, whatever the list says.
      expect(found(own.host, TOUCHED)).toEqual(TOUCHED.filter((t) => t !== 'handed-by-spread'))
      expect((await built('tags-none.js', { dropTestTags: [] })).sha256).toBe(small.sha256)
    })

    it.each([[true], [['Quiet', 'Card']]])('takes nothing else: all is the same to a person (%j)', async (drop) => {
      const [usual, small] = [await built('tags.js'), await built('tags-small.js', { dropTestTags: drop })]
      const drawn = (host: TestHost) =>
        host.findAll({}).map(({ type, props: { testTag: _, ...props } = {} }) => ({ type, ...props }))
      expect(drawn(usual.host).length).toBeGreaterThan(SHOWN.length + TOUCHED.length)
      expect(drawn(small.host)).toEqual(drawn(usual.host))
      for (const { host } of [usual, small]) {
        for (const tag of ['pressed', 'spread', 'button', 'own-card']) await host.press(tag)
        expect(host.findAll({ type: 'Text' }).map((n) => n.props?.text)).toContain('4 times')
        expect(host.errors).toEqual([])
      }
    })
  })

  describe('the icon of a widget', () => {
    const WHY = 'widget "a" icon "no-such-icon" is not in the catalogue\'s icons; hosts draw a neutral square'
    const app = (icon: string) => `
      import { defineApp, defineWidget, Page, Text, Widget } from '@iii-dev/native-ui'
      const a = defineWidget({ title: 'A', icon: '${icon}', sizes: ['S'], view: () => <Widget><Text>a</Text></Widget> })
      defineApp({ pages: { root: () => <Page title="A"><Text>a</Text></Page> }, widgets: { a } })
    `
    const built = async (name: string, icon: string, options: Partial<BuildOptions> = {}) => {
      const outfile = join(dir, `${name}.js`)
      const r = await buildNativeUi({
        entry: write(`${name}.tsx`, app(icon)),
        outfile,
        ns: 'demo',
        ...options,
        watch: false,
      })
      return { ...r, source: readFileSync(outfile, 'utf8') }
    }
    const ASKED = [{ dropTestTags: true }, { shortChildren: true }, { dropTestTags: true, shortChildren: true }]

    it('fails the build where the bundle doesn’t carry the names, and leaves the file as it was', async () => {
      for (const [i, options] of ASKED.entries()) {
        const good = await built(`icon-${i}`, 'box', options)
        expect(good.source).not.toContain('app-window')
        expect(good.widgets).toMatchObject([{ id: 'a', icon: 'box' }])
        await expect(built(`icon-${i}`, 'no-such-icon', options)).rejects.toThrow(WHY)
        expect(readFileSync(join(dir, `icon-${i}.js`), 'utf8')).toBe(good.source)
      }
    })

    it('is said by the app itself, in the same words, in a bundle that carries them', async () => {
      const said = async (source: string) => {
        const host = await createTestHost({ bundle: source, ns: 'demo' })
        return host.logs.map((l) => l.message).join('\n')
      }
      for (const [name, options] of [
        ['icon-usual', {}],
        // Nobody looks at it here: the bundle has to.
        ['icon-unseen', { dropTestTags: true, smoke: false }],
      ] as const) {
        const r = await built(name, 'no-such-icon', options)
        expect(r.source).toContain('app-window')
        expect(await said(r.source)).toContain(WHY)
      }
    })
  })

  describe('shortChildren', () => {
    const built = async (name: string, options: Partial<BuildOptions> = {}, fixture = 'parents') => {
      const outfile = join(dir, name)
      const entry = join(pkg, `test/fixtures/${fixture}.tsx`)
      const r = await buildNativeUi({ entry, outfile, ns: 'demo', ...options, watch: false })
      const source = readFileSync(outfile, 'utf8')
      const host = await createTestHost({ bundle: source, ns: 'demo' })
      await host.mount('root')
      return { ...r, host, source }
    }
    const getters = (source: string) => source.split('get children(){').length - 1
    /** Built both ways: what each says under a tag, which is to be the same. */
    const both = async () => [await built('parents.js'), await built('parents-short.js', { shortChildren: true })]
    const said = (host: TestHost, tag: string) => JSON.parse(String(host.find(tag).props?.text))

    it('writes in only what is in a module of its own, which no other bundle reads', () => {
      // esbuild counts the letters of all it reads for its short names: a helper nobody uses renames things elsewhere.
      const [build, helpers, renderer] = ['build.mjs', 'getters.ts', 'renderer.ts'].map((f) =>
        readFileSync(join(pkg, 'src', f), 'utf8'),
      )
      const written = [...build.matchAll(/\binstead\('(\w+)', (\w+)\)/g)]
      expect(written.map(([, name, from]) => [name, from])).toEqual([
        ['createParent', 'GETTERS'],
        ['createGetters', 'GETTERS'],
      ])
      for (const [, name] of written) {
        expect(helpers).toMatch(new RegExp(`^export (const|function) ${name}\\b`, 'm'))
        expect(renderer).not.toContain(name)
      }
    })

    it('leaves the bundle as it is unless it is asked for', async () => {
      const usual = await built('parents.js')
      expect((await built('parents-off.js', { shortChildren: false })).sha256).toBe(usual.sha256)
      expect(usual.source).not.toContain('"children",{get:')
    })

    it('writes them in fewer bytes, all that JSX made', async () => {
      const [usual, short] = await both()
      expect(getters(usual.source)).toBeGreaterThan(15)
      // What is left is written by hand, or beside a spread, which Solid gives another shape.
      expect(getters(short.source)).toBeLessThan(5)
      expect(short.bytes).toBeLessThan(usual.bytes)
    })

    it('defines the same getter: enumerable, configurable, without a setter, last', async () => {
      for (const { host } of await both()) {
        expect(said(host, 'described')).toEqual({
          get: 'function',
          set: 'undefined',
          enumerable: true,
          configurable: true,
          keys: ['a', 'b', 'children'],
        })
      }
    })

    it('reads them when somebody asks, and again each time', async () => {
      for (const { host } of await both())
        expect(said(host, 'read')).toEqual({ before: 0, after: 2, twice: ['child', 'child'] })
    })

    it('is the same to mergeProps, splitProps and a spread, and follows what changes', async () => {
      for (const { host } of await both()) {
        const now = (n: number) => {
          expect(said(host, 'merged')).toEqual({ of: `kept ${n}`, a: 5, b: 2, get: 'function', enumerable: true })
          expect(said(host, 'split')).toEqual({ mine: ['children'], rest: ['a', 'b'], get: 'function', of: n + 1 })
          expect(said(host, 'spread')).toEqual({ a: 1, children: n + 2 })
          expect(host.find('passed').props?.text).toBe(`passed ${n}`)
          expect(host.find('shown').props?.text).toBe(n ? `shown ${n}` : 'not yet')
        }
        now(0)
        await host.press('more')
        now(1)
        await host.press('more')
        now(2)
        expect([host.errors, host.exceptions, host.violations]).toEqual([[], [], []])
      }
    })

    it('keeps `this` and `arguments`: the ones each getter had', async () => {
      for (const { host } of await both()) {
        expect(said(host, 'this')).toEqual(['counter', ['counter'], 2])
        expect(said(host, 'own')).toBe('7 0')
        expect(said(host, 'arguments')).toBe(0)
      }
    })

    describe('a choice, and letters outside ASCII', () => {
      const pair = async () => [
        await built('choices.js', {}, 'choices'),
        await built('choices-short.js', { shortChildren: true }, 'choices'),
      ]
      const memos = async (shortChildren: boolean) => {
        const r = await built(`choices-long-${shortChildren}.js`, { shortChildren, minify: false }, 'choices')
        return r.source.slice(r.source.indexOf('fixtures/choices.tsx')).match(/\bmemo\d*\(\(\) =>/g)?.length ?? 0
      }

      it('is as Solid writes it unless it is asked for', async () => {
        const [usual] = await pair()
        expect((await built('choices-off.js', { shortChildren: false }, 'choices')).sha256).toBe(usual.sha256)
        // Nothing but ASCII: as every bundle was so far.
        expect(usual.source).toMatch(/^[\0-\x7f]*$/)
      })

      it('between two values has no memo of its own, and between elements keeps it', async () => {
        // Solid gives one to the tone, the text and the two rows: the rows, which hold elements, keep theirs.
        expect([await memos(false), await memos(true)]).toEqual([4, 2])
      })

      it('says the same, and makes no element again while its answer is the same', async () => {
        const [usual, short] = await pair()
        for (let n = 0; n < 6; n++) {
          const [a, b] = [usual, short].map(({ host }) =>
            ['text', 'element', 'either', 'matches', 'many', 'few', 'some'].map((tag) => host.findAll(tag)),
          )
          expect(b).toEqual(a)
          const root = [usual, short].map(({ host }) => host.findAll({ type: 'Column' }).map((c) => c.props))
          expect(root[1]).toEqual(root[0])
          for (const { host } of [usual, short]) await host.press('more')
        }
        for (const { host } of [usual, short]) {
          // The second and the third there were: four more presses made none.
          expect(['many', 'some'].map((tag) => host.find(tag).props?.text)).toEqual([
            'many, element 3',
            'some, element 2',
          ])
          expect([host.errors, host.exceptions, host.violations]).toEqual([[], [], []])
        }
      })

      it('is counted and hashed by its bytes, and has the letters as they are', async () => {
        const [, short] = await pair()
        expect(short.source).toContain('It isn’t many… · é ñ 日本 🙂 😀 \\uD83D')
        const file = readFileSync(join(dir, 'choices-short.js'))
        expect([short.bytes, short.sha256]).toEqual([file.length, createHash('sha256').update(file).digest('hex')])
        expect(short.bytes).toBeGreaterThan(short.source.length)
        expect(short.host.find('text').props?.text).toBe('It isn’t many… · é ñ 日本 🙂 😀 \ud83d')
      })
    })

    describe('the other props', () => {
      const both = async () => [
        await built('getters.js', {}, 'getters'),
        await built('getters-short.js', { shortChildren: true }, 'getters'),
      ]
      const left = (source: string) => source.match(/\bget [\w$]+\(\)\{return/g)?.length ?? 0

      it('are fewer bytes too, and a bundle that doesn’t ask for it has none of it', async () => {
        const [usual, short] = await both()
        expect(short.bytes).toBeLessThan(usual.bytes)
        expect(left(short.source)).toBeLessThan(left(usual.source) / 2)
        expect((await built('getters-off.js', { shortChildren: false }, 'getters')).sha256).toBe(usual.sha256)
      })

      it('are the same getters, by the same names', async () => {
        for (const { host } of await both())
          expect(said(host, 'shape')).toEqual({
            keys: ['a', 'b', 'c', 'data-d'],
            has: ['a', 'b', 'c', 'data-d'],
            own: true,
            a: ['function', 'undefined', true, true],
            b: 'undefined',
          })
      })

      it('are read when somebody asks, and again each time', async () => {
        for (const { host } of await both()) expect(said(host, 'read')).toEqual({ before: 0, twice: [1, 2] })
      })

      it('throw who reads them, each time, and nobody else', async () => {
        for (const { host } of await both()) {
          expect(said(host, 'throws')).toEqual(['no such thing', 'no such thing', 0])
          expect(host.find('fell').props?.text).toBe('no such thing')
        }
      })

      it('give way to a spread that comes after them, and win over one that comes before', async () => {
        for (const { host } of await both()) {
          const now = (n: number) => {
            expect(said(host, 'spread-first')).toEqual([`getter ${n}`, 'spread'])
            expect(said(host, 'spread-last')).toEqual(['spread', 'spread'])
            expect(said(host, 'spread-between')).toEqual(['spread', `getter ${n}`])
            expect(said(host, 'spread-live')).toEqual([`live ${n}`, n])
          }
          now(0)
          await host.press('more')
          now(1)
        }
      })

      it('give way to the same name written after them, and win over it before', async () => {
        const entry = write(
          'twice.tsx',
          `import { Column, createSignal, defineApp, Text } from '@iii-dev/native-ui'
          const Said = (props) => <Text testTag={props.name}>{JSON.stringify([props.a, props.b])}</Text>
          const [n] = createSignal(1)
          defineApp({ pages: { root: () => (
            <Column>
              <Said name="plain" a={n() + 1} b={n()} a="last" />
              <Said name="getter" a="first" b={n()} a={n() + 1} />
            </Column>
          ) } })`,
        )
        for (const shortChildren of [false, true]) {
          const outfile = join(dir, `twice-${shortChildren}.js`)
          await buildNativeUi({ entry, outfile, ns: 'demo', shortChildren })
          const host = await createTestHost({ bundle: readFileSync(outfile, 'utf8'), ns: 'demo' })
          await host.mount('root')
          expect([said(host, 'plain'), said(host, 'getter')]).toEqual([
            ['last', 1],
            [2, 1],
          ])
        }
      })

      it('follow what changes, also where they are taken apart late', async () => {
        for (const { host } of await both()) {
          for (let n = 0; n < 3; n++) {
            if (n) await host.press('more')
            const rest = { b: 1, c: n * 2 }
            expect(said(host, 'late')).toEqual({ first: 0, a: n, rest })
            expect(said(host, 'merged')).toEqual({ a: `getter ${n}`, b: 'plain', c: 'default', get: 'function' })
            expect(said(host, 'follows')).toEqual([0, 1, 2].slice(0, n + 1))
            expect(host.find('shown').props?.text).toBe(n ? `shown ${n}` : 'not yet')
          }
          expect(said(host, 'this')).toEqual([['counter'], 2])
          expect([host.errors, host.exceptions, host.violations]).toEqual([[], [], []])
        }
      })
    })

    it('draws the same, with or without the other option', async () => {
      const drawn = (host: TestHost) =>
        host.findAll({}).map(({ type, props: { testTag: _, ...props } = {} }) => ({ type, ...props }))
      const [usual, short] = [
        await built('tags.js', {}, 'tags'),
        await built('tags-short.js', { dropTestTags: true, shortChildren: true }, 'tags'),
      ]
      expect(drawn(short.host)).toEqual(drawn(usual.host))
    })
  })

  describe("a widget's place", () => {
    const widget = (rest: string) =>
      `import { defineApp, defineWidget, Text, Widget } from '@iii-dev/native-ui'
const w = defineWidget({ title: 'One', icon: 'box', view: () => <Widget><Text>one</Text></Widget>, ${rest} })
defineApp({ pages: { root: () => <Text>root</Text> }, widgets: { w } })
`
    const home = widget("sizes: ['M']")
    const both = widget(
      "sizes: ['M'], places: ['dashboard', 'context'], context: { of: 'demo::one' }, text: () => 'One'",
    )
    const CONTEXT = 'which one of the Context needs'

    it("brings in what the Context needs only where a widget stands there, whatever else it can't do", async () => {
      const built = async (name: string, source: string, smoke = true) => {
        const outfile = join(dir, `${name}.js`)
        const r = await buildNativeUi({ entry: write(`${name}.tsx`, source), outfile, ns: 'demo', smoke })
        return { r, source: readFileSync(outfile, 'utf8') }
      }
      const [one, two, blind] = [
        await built('at-home', home),
        await built('at-both', both),
        await built('at-home-blind', home, false),
      ]
      expect(one.source).not.toContain(CONTEXT)
      expect(two.source).toContain(CONTEXT)
      expect(two.r.widgets).toMatchObject([{ id: 'w', sizes: ['M'], places: ['dashboard', 'context'], catalog: 10 }])
      // Without the smoke run nobody knows, so it is there.
      expect(blind.source).toContain(CONTEXT)
      expect(two.r.bytes - one.r.bytes).toBeGreaterThan(2000)
    })

    it('finds it in watch mode too', async () => {
      const entry = write('at-watched.tsx', home)
      const outfile = join(dir, 'at-watched.js')
      const lines: string[] = []
      const log = { info() {}, warn() {}, error: (m: string) => lines.push(m) }
      const watcher = await buildNativeUi({ entry, outfile, ns: 'demo', watch: true, log })
      const until = async (check: () => boolean) => {
        for (let i = 0; i < 100 && !check(); i++) await new Promise((r) => setTimeout(r, 50))
        return check()
      }
      try {
        expect(await until(() => existsSync(outfile))).toBe(true)
        expect(readFileSync(outfile, 'utf8')).not.toContain(CONTEXT)
        writeFileSync(entry, both)
        expect(await until(() => readFileSync(outfile, 'utf8').includes(CONTEXT))).toBe(true)
        expect(lines).toEqual([])
      } finally {
        await watcher.stop()
      }
    })
  })

  describe('the person’s files', () => {
    const page = (press: string, head = '') =>
      `import { Button, defineApp, iii } from '@iii-dev/native-ui'
${head}
defineApp({ pages: { root: () => <Button testTag="go" text="Go" onPress={() => { ${press} }} /> } })\n`
    const built = async (name: string, source: string, more: { dropFiles?: boolean } = {}) => {
      const outfile = join(dir, `${name}.js`)
      const r = await buildNativeUi({ entry: write(`${name}.tsx`, source), outfile, ns: 'demo', log: quiet, ...more })
      return { ...r, source: readFileSync(outfile, 'utf8') }
    }
    const quiet = { info() {}, warn() {}, error() {} }
    const has = (source: string) => source.includes('connection_lost')
    /** The bundle asks, and the iii app is there to answer. */
    const picks = async (bundle: string) => {
      const h = await createTestHost({ bundle, ns: 'demo' })
      await h.mount('root')
      await h.press('go')
      return h.requests.map((r) => r.method)
    }

    it('are in a bundle that asks for them, and cost no other more than their numbers', async () => {
      const none = await built('files-none', page('void iii.storage.keys()'))
      const some = await built('files-some', page('void iii.files.pick()'))
      expect([has(none.source), has(some.source)]).toEqual([false, true])
      expect(await picks(some.source)).toEqual(['filesPick'])
      expect(await picks(none.source)).toEqual(['storageKeys'])
      expect(some.bytes - none.bytes).toBeGreaterThan(700)
      expect(some.bytes - none.bytes).toBeLessThan(1200)
    })

    const WAYS: [string, string, string?][] = [
      ['taken apart', 'void pick()', 'const { pick } = iii.files'],
      ['taken from the whole object', 'void files.pick()', 'const { files } = iii'],
      ['by their names as text', "void iii['files']['pick']()"],
      ['under another name', 'void mine.files.pick()', 'const mine = iii'],
      ['with a question mark', 'void iii?.files?.pick()'],
    ]
    it.each(WAYS)('are there however an app writes it: %s', async (name, press, head) => {
      const { source } = await built(`files-${name.replaceAll(' ', '-')}`, page(press, head))
      expect(await picks(source)).toEqual(['filesPick'])
    })

    it('stay out of an app that has the words for something else, once it says so', async () => {
      const source = page(
        'void iii.storage.set(note, pick(files.length))',
        "const files = [4]\nconst pick = (n: number) => n + 1\nconst note = 'iii files, pick one'",
      )
      const [asked, said] = [await built('files-words', source), await built('files-told', source, { dropFiles: true })]
      expect([has(asked.source), has(said.source)]).toEqual([true, false])
      expect(await picks(said.source)).toEqual(['storageSet'])
    })

    it.each(WAYS)('stop a build that says it never asks: %s', async (name, press, head) => {
      const told = built(`files-not-${name.replaceAll(' ', '-')}`, page(press, head), { dropFiles: true })
      await expect(told).rejects.toThrow(/dropFiles: this app asks/)
    })

    it('are there for a file of the app that asks for them, whatever it is written in', async () => {
      write('asks.js', "import { iii } from '@iii-dev/native-ui'\nexport const { files } = iii\n")
      write('choose.ts', "import { files } from './asks'\nexport const choose = (max: number) => files.pick({ max })\n")
      const { source } = await built('files-apart', page('void choose(3)', "import { choose } from './choose'"))
      expect(await picks(source)).toEqual(['filesPick'])
    })

    it('are there for a message field that takes them, and not for one that doesn’t', async () => {
      const field = (more: string) =>
        `import { defineApp, MessageField } from '@iii-dev/native-ui'
defineApp({ catalog: 13, pages: { root: () => <MessageField testTag="field" ${more} /> } })\n`
      const takes = await built(
        'files-field',
        field('takesFiles onFiles={([one]) => void one.sendTo({ fn: "demo::add", args: { data: "$data" } })}'),
      )
      const h = await createTestHost({ bundle: takes.source, ns: 'demo', calls: { 'demo::add': () => null } })
      await h.mount('root')
      expect(await h.field('field').paste({ files: [{ name: 'a.txt', bytes: 'hello' }] })).toBe('files')
      expect(h.requests.map((r) => r.method)).toEqual(['filesSend'])
      const none = await built('files-field-none', field('onSubmit={() => {}}'))
      expect([has(takes.source), has(none.source)]).toEqual([true, false])
    })

    it('are not there for words that only a comment has', async () => {
      const { source } = await built('files-said', page('void iii.storage.keys()', '/* files to pick */'))
      expect(has(source)).toBe(false)
    })

    it('come once an app that is watched begins to ask for them', async () => {
      const entry = write('files-watched.tsx', page('void iii.storage.keys()'))
      const outfile = join(dir, 'files-watched.js')
      const watcher = await buildNativeUi({ entry, outfile, ns: 'demo', watch: true, log: quiet })
      const there = async (wanted: boolean) => {
        for (let i = 0; i < 100; i++) {
          if (existsSync(outfile) && has(readFileSync(outfile, 'utf8')) === wanted) return true
          await new Promise((r) => setTimeout(r, 50))
        }
        return false
      }
      try {
        expect(await there(false)).toBe(true)
        writeFileSync(entry, page('void iii.files.pick()'))
        expect(await there(true)).toBe(true)
      } finally {
        await watcher.stop()
      }
    })

    it('leave an app that doesn’t build to say why by itself', async () => {
      const entry = write('files-broken.tsx', page('void nothing(', "import './not-there'"))
      await expect(
        buildNativeUi({ entry, outfile: join(dir, 'files-broken.js'), ns: 'demo', log: quiet }),
      ).rejects.toThrow(/files-broken/)
    })
  })

  it('rebuilds in watch mode and leaves the last good bundle on a broken change', async () => {
    const entry = write(
      'watched.tsx',
      "import { defineApp, Text } from '@iii-dev/native-ui'\ndefineApp({ pages: { root: () => <Text>one</Text> } })\n",
    )
    const outfile = join(dir, 'watched.js')
    const lines: string[] = []
    const log = {
      info: (m: string) => lines.push(m),
      warn: (m: string) => lines.push(m),
      error: (m: string) => lines.push(m),
    }
    const watcher = await buildNativeUi({ entry, outfile, ns: 'demo', watch: true, log })
    const until = async (check: () => boolean) => {
      for (let i = 0; i < 100 && !check(); i++) await new Promise((r) => setTimeout(r, 50))
      return check()
    }
    try {
      expect(await until(() => existsSync(outfile) && readFileSync(outfile, 'utf8').includes('one'))).toBe(true)
      writeFileSync(
        entry,
        "import { defineApp, Text } from '@iii-dev/native-ui'\ndefineApp({ pages: { root: () => <Text>two</Text> } })\n",
      )
      expect(await until(() => readFileSync(outfile, 'utf8').includes('two'))).toBe(true)
      writeFileSync(entry, "import { defineApp } from '@iii-dev/native-ui'\ndefineApp({ pages: {} })\n")
      expect(await until(() => lines.some((l) => l.includes('build failed')))).toBe(true)
      expect(readFileSync(outfile, 'utf8')).toContain('two')
    } finally {
      await watcher.stop()
    }
  })
})
