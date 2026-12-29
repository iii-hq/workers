/** `shareStrings`: what is said many times is written once, and the program stays the same. */
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { runInNewContext } from 'node:vm'
import { afterAll, describe, expect, it } from 'vitest'
import { type BuildOptions, buildNativeUi } from '../src/build.mjs'
import { checkShared, shareStrings as shareWorth } from '../src/shared-strings.mjs'
import { createTestHost } from '../src/testing/index.mjs'
import { pkg } from './helpers'

const dir = mkdtempSync(join(tmpdir(), 'native-ui-strings-'))
afterAll(() => rmSync(dir, { recursive: true, force: true }))
const quiet = { info() {}, warn() {}, error() {} }

/** Each one that saves a byte: what is shared of a real bundle has to save more. */
const shareStrings = (source: string) => shareWorth(source, 1)
/** A bundle around `body`, which calls `out` with what it finds. */
const bundle = (body: string) => `"use strict";(()=>{${body}})();\n`
const run = (source: string) => {
  const found: unknown[] = []
  runInNewContext(source, { out: (...of: unknown[]) => found.push(...of) })
  return JSON.parse(JSON.stringify(found))
}
/** Shared, and the same when it runs; without the line that says each once. */
const shared = (body: string) => {
  const { source, names } = shareStrings(bundle(body))
  expect(() => checkShared(bundle(body), source, names)).not.toThrow()
  expect(run(source)).toEqual(run(bundle(body)))
  return { names, rest: source.replace(/(\(\(\)=>\{)var [^;]*;/, '$1'), source }
}
const LONG = 'a long one'
const MANY = `out("${LONG}","${LONG}","${LONG}");`

describe('a string that is said many times', () => {
  it('is written once, and read by the shortest name that nobody has', () => {
    const { source, names } = shareStrings(bundle(`let a="${LONG}",b="${LONG}";${MANY}`))
    expect(source).toBe(bundle(`var c="${LONG}";let a=c,b=c;out(c,c,c);`))
    expect([...names]).toEqual([['c', LONG]])
  })

  it('stays where it is unless that is fewer bytes', () => {
    for (const body of ['out("ab","ab");', `out("${LONG}");`, 'out("","","","","");', 'out(1)'])
      expect(shareStrings(bundle(body)), body).toEqual({ source: bundle(body), names: new Map() })
    // Two of the short one cost more than they give, and the long one pays by itself.
    expect(shareStrings(bundle(`out("ab","ab");${MANY}`)).source).toBe(
      bundle(`var a="${LONG}";out("ab","ab");out(a,a,a);`),
    )
  })

  it('is worth a name of its own from a hundred bytes on, which is what it costs to look for it', () => {
    // Ten letters and their quotes: a name of one letter saves 11 in each place, and saying it once costs 15.
    const [few, enough] = [10, 11].map((n) => bundle(`out(${Array(n).fill('"0123456789"').join()});`))
    expect(shareWorth(few).names.size).toBe(0)
    expect(shareStrings(few).names.size).toBe(1)
    expect([...shareWorth(enough).names]).toEqual([['a', '0123456789']])
  })

  it('counts bytes, not letters, and is one string however it is quoted', () => {
    const { source } = shareStrings(bundle(`out("…é日","…é日",'…é日');`))
    expect(source).toBe(bundle('var a="…é日";out(a,a,a);'))
  })

  it('takes no name that is there, a global’s and a property’s too', () => {
    const { rest, names } = shared(`((a,b)=>{const f={c:1,d(){return typeof e}};${MANY}out(a,b,f.c,f.d())})(1,2);`)
    expect([...names.keys()]).toEqual(['g'])
    expect(rest).toContain('typeof e')
  })

  it('gives the shorter name to the one that is there more often, and no word of the language', () => {
    const words = Array.from({ length: 4000 }, (_, i) => `word ${i}`)
    const all = words.flatMap((w, i) => (i === 7 ? [w, w, w, w] : [w, w, w]))
    const { names, source } = shareStrings(bundle(`out(${all.map((w) => `"${w}"`).join()});`))
    expect(names.get('a')).toBe('word 7')
    expect(names.size).toBe(4000)
    // Enough of them to come by every pair of letters.
    expect(names.has('dp')).toBe(true)
    expect(['do', 'if', 'in'].filter((word) => names.has(word))).toEqual([])
    expect(run(source)).toEqual(all)
  })
})

describe('what is not a value', () => {
  it('is no key, of an object or of a class', () => {
    const { rest } = shared(`
      const o={"a long one":1,"a long one x":2,get "a long one"(){return 3},"a long one"(){return 4}};
      class C{"a long one"=5;static "a long one"(){return 6}}
      const {"a long one":taken}=new C;
      ${MANY}out(Object.keys(o),typeof o["a long one"],taken,C["a long one"]());`)
    expect(rest.match(/"a long one"/g)).toHaveLength(6)
    expect(rest).toContain('typeof o[a]')
  })

  it('is no directive, of the bundle or of a function', () => {
    const body = `"use strict";const f=function(){"use strict";return this===undefined};out(f(),"use strict","use strict","use strict","use strict");`
    const { source } = shareStrings(bundle(body))
    expect(source).toBe(
      `"use strict";(()=>{"use strict";var a="use strict";const f=function(){"use strict";return this===undefined};out(f(),a,a,a,a);})();\n`,
    )
    expect(run(source)).toEqual(run(bundle(body)))
  })

  it('is no text of a template, tagged or not, and no regular expression', () => {
    const { rest } = shared(`
      const tag=(s,...v)=>[s.join("|"),s.raw[0],...v],same=s=>s,f=()=>same\`a long one\`;
      ${MANY}out(\`a long one \${"a long one"}\`,tag\`a long one \\n\${"a long one"}\`,f()===f(),/"a long one"/.test('"a long one"'));`)
    expect(rest).toContain(`\`a long one \${a}\``)
    expect(rest).toContain(`tag\`a long one \\n\${a}\``)
    expect(rest).toContain('same`a long one`')
    expect(rest).toContain('/"a long one"/')
  })

  it('is not what an import names', () => {
    const body = `if(0){import("a long one");require("a long one")}${MANY}`
    const { rest } = shared(body)
    expect(rest).toContain('import("a long one")')
    expect(rest).toContain('require("a long one")')
    expect(() => shareStrings(`import x from "a long one";${bundle(MANY)}`)).toThrow()
  })
})

describe('what finds a name, or its lack', () => {
  const sloppy = (body: string) => `(()=>{${body}})();`
  it('fails, where it could find the new ones: a direct eval, and with', () => {
    for (const body of [`out(eval("typeof a"));${MANY}`, `with({a:1}){${MANY}}`])
      expect(() => shareStrings(sloppy(body)), body).toThrow(/a direct eval or a with \(at \d+\)/)
    // One that isn't direct sees the global names only.
    const far = sloppy(`out((0,eval)("typeof a"));${MANY}`)
    expect(shareStrings(far).names.size).toBe(1)
    expect(run(shareStrings(far).source)).toEqual(run(far))
  })
  it('is left alone, where a name says something else: delete', () => {
    const was = sloppy(`out(delete "${LONG}");${MANY}`)
    const { source, names } = shareStrings(was)
    expect(source).toContain(`delete "${LONG}"`)
    expect(() => checkShared(was, source, names)).not.toThrow()
    expect(run(source)).toEqual(run(was))
    expect(run(source)[0]).toBe(true)
  })
})

describe('where a name needs room', () => {
  it('has it at the very beginning, after the line that says what each is', () => {
    const { source } = shareStrings(`(()=>{"${LONG}".length;${MANY}})();`)
    expect(source).toBe(`(()=>{var a="${LONG}";a.length;out(a,a,a);})();`)
  })
  it('has it after a word and before one: return, case, typeof, in, of, else', () => {
    const { rest } = shared(`
      const f=x=>{switch(x){case"a long one":return"a long one";default:return typeof"a long one"}};
      const o={"a long one":1};let g;if(0)g=1;else"a long one".length;
      for(const c of"a long one")g=c;
      ${MANY}out(f("a long one"),f("no"),"a long one"in o,g,(()=>{try{throw"a long one"}catch(e){return e}})());`)
    for (const said of ['case a:return a;', 'typeof a}', 'else a.length', 'of a)', 'out(f(a)', 'a in o', 'throw a}'])
      expect(rest).toContain(said)
  })

  it('compares as before: typeof x === and a switch', () => {
    const { rest } = shared(`
      const is=x=>typeof x==="function"?"function":typeof x==="string"?"string":"none";
      const s=x=>{switch(typeof x){case"string":return"string";case"function":return"function"}return"none"};
      out([1,"",is].map(is),[1,"",is].map(s),"string","function","none");`)
    expect(rest).toMatch(/typeof x===\w\?/)
    expect(rest).toMatch(/case \w:return \w/)
  })
})

describe('the check of what came out', () => {
  const was = bundle(`const o={k:"${LONG}"};${MANY}`)
  const { source, names } = shareStrings(was)
  it('lets the same program through, and one with nothing shared', () => {
    expect(() => checkShared(was, source, names)).not.toThrow()
    expect(() => checkShared('out(1)', 'out(1)', new Map())).not.toThrow()
  })
  it('stops one that has two strings in each other’s place', () => {
    const two = bundle('out("the one here","the other one","the one here","the other one");')
    const { source, names } = shareStrings(two)
    expect(source).toContain('out(a,b,a,b)')
    expect(() => checkShared(two, source.replace('out(a,b', 'out(b,a'), names)).toThrow(/not the same program/)
  })
  it.each<[string, (s: string) => string, RegExp]>([
    ['doesn’t parse', (s) => s.replace('out(', 'out(('), /doesn't parse/],
    ['says another string', (s) => s.replace(LONG, 'another'), /not the same program/],
    ['has a key more', (s) => s.replace('{k:', '{k:1,j:'), /not the same program/],
    ['has another key', (s) => s.replace('{k:', '{j:'), /not the same program/],
    ['reads the name where no string was', (s) => s.replace('out(a', 'a(a'), /not the same program/],
    ['misses one', (s) => s.replace('a,a,a', 'a,a'), /not the same program/],
    ['has a string that changed', (s) => s.replace('a,a,a', 'a,"b",a'), /not the same program/],
    ['says it later', (s) => s.replace('var ', 'let '), /not the same program/],
    ['says nothing', (s) => s.replace(/var [^;]*;/, ''), /not the same program/],
  ])('stops one that %s', (_, spoil, why) => {
    const spoilt = spoil(source)
    expect(spoilt).not.toBe(source)
    expect(() => checkShared(was, spoilt, names)).toThrow(why)
  })
})

describe('buildNativeUi with shareStrings', () => {
  async function built(entry: string, name: string, options: Partial<BuildOptions> = {}) {
    const outfile = join(dir, name)
    const r = await buildNativeUi({ entry, outfile, ns: 'demo', log: quiet, ...options, watch: false })
    return { ...r, source: readFileSync(outfile, 'utf8') }
  }
  const TAGS = join(pkg, 'test/fixtures/tags.tsx')

  it('leaves the bundle as it is unless it is asked for', async () => {
    const usual = await built(TAGS, 'usual.js')
    expect((await built(TAGS, 'off.js', { shareStrings: false })).sha256).toBe(usual.sha256)
    const small = await built(TAGS, 'on.js', { shareStrings: true })
    expect(small.bytes).toBeLessThan(usual.bytes)
    expect(small.bytes).toBe(Buffer.byteLength(small.source))
    expect(shareWorth(usual.source).source).toBe(small.source)
  })

  it('is measured with its strings shared: an app that fits so is built', async () => {
    const entry = join(dir, 'many.tsx')
    writeFileSync(
      entry,
      `import { defineApp, Text } from '@iii-dev/native-ui'
      const said = [${Array.from({ length: 200 }, () => `'${'x'.repeat(900)}'`).join()}, Date.now()]
      defineApp({ pages: { root: () => <Text>{said.join('')}</Text> } })`,
    )
    await expect(built(entry, 'many.js', { failBytes: 262_144 })).resolves.toMatchObject({
      warnings: [expect.anything()],
    })
    expect((await built(entry, 'many.js', { shareStrings: true })).warnings).toEqual([])
  })

  const apps = (at: string) => readdirSync(join(pkg, at)).map((name) => join(at, name))
  it.each(
    [...apps('conformance/apps'), ...apps('test/fixtures')].filter((f) => f.endsWith('.tsx')),
  )('sends the host the same: %s', async (entry) => {
    const seen = []
    const said = (logs: unknown) => JSON.stringify(logs).replace(/at \S+ \(native\.js[^)]*\)/g, 'at')
    for (const shareStrings of [false, true]) {
      const { source } = await built(join(pkg, entry), 'app.js', { shareStrings, smoke: false, shortChildren: true })
      const host = await createTestHost({ bundle: source, ns: 'demo' })
      for (const { name } of host.ready.pages) await host.mount(name, {}).catch(() => undefined)
      await host.tick(300).catch(() => undefined)
      seen.push([host.ready, host.tree(), said(host.logs), host.errors.map((e) => e.message), host.violations])
      host.dispose()
    }
    expect(seen[1]).toEqual(seen[0])
  })
})
