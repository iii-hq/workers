// node build.mjs → dist/sdk.js, what is in front of every widget's compiled file, and dist/sdk.json, what the compiler
// knows of it: its names and icons, each component's props with the values they take, and their words for the guide.
// src/sdk.rs embeds both (build.rs runs this when the sources are newer than dist/).
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { nativeUiPlugin } from '@iii-dev/native-ui/build'
import catalog from '@iii-dev/native-ui/catalog.json' with { type: 'json' }
import esbuild from 'esbuild'
import ts from 'typescript'
import { propsNotHad, WORDS_LEFT_OUT, whyNot } from './src/left-out.mjs'
import { LEAST, laterOf } from './src/since.mjs'

const here = fileURLToPath(new URL('.', import.meta.url))
const INDEX = `${here}src/index.ts`
/** The name the bundles run under: agents' code, as the hosts and the engine know it. */
const NS = 'widget'

/** The SDK's record of what each catalogue added: only its sources have it. */
async function readSince() {
  const index = fileURLToPath(import.meta.resolve('@iii-dev/native-ui'))
  const { outputFiles } = await esbuild.build({
    entryPoints: [join(dirname(index), 'generated/catalog.ts')],
    bundle: true,
    write: false,
    format: 'esm',
    logLevel: 'error',
  })
  const { SINCE } = await import(`data:text/javascript;base64,${Buffer.from(outputFiles[0].text).toString('base64')}`)
  return SINCE
}

/** What the SDK's components take, read from its own types. */
function readTypes(SINCE) {
  const program = ts.createProgram([INDEX], {
    target: ts.ScriptTarget.ES2020,
    lib: ['lib.es2020.d.ts'],
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    jsx: ts.JsxEmit.Preserve,
    jsxImportSource: 'solid-js',
    strict: true,
    skipLibCheck: true,
    noEmit: true,
    types: [],
  })
  const checker = program.getTypeChecker()
  const text = (symbol) => ts.displayPartsToString(symbol.getDocumentationComment(checker)).replace(/\s+/g, ' ').trim()

  /**
   * What a literal may be there: `n` a number, `b` true or false, `s` a text, `f` a function, `o` an object, `l` a list,
   * `e:a|b` one of these words, `a:a|b` a list of them, `*` anything.
   */
  const kindOf = (type, less = [], inList = false) => {
    const found = { words: new Set(), any: false, n: false, b: false, s: false, f: false, o: false, l: false, list: '' }
    for (const one of type.isUnion() ? type.types : [type]) {
      const { flags } = one
      if (flags & (ts.TypeFlags.Undefined | ts.TypeFlags.Null | ts.TypeFlags.Void)) continue
      if (flags & ts.TypeFlags.StringLiteral) found.words.add(one.value)
      else if (flags & (ts.TypeFlags.BooleanLiteral | ts.TypeFlags.Boolean)) found.b = true
      else if (flags & (ts.TypeFlags.Number | ts.TypeFlags.NumberLiteral)) found.n = true
      else if (flags & ts.TypeFlags.String) found.s = true
      else if (flags & (ts.TypeFlags.Any | ts.TypeFlags.Unknown | ts.TypeFlags.TypeParameter)) found.any = true
      else if (checker.getSignaturesOfType(one, ts.SignatureKind.Call).length) found.f = true
      else if (flags & ts.TypeFlags.Object && checker.typeToString(one).startsWith('Binding')) continue
      else if (checker.isTupleType(one)) found.l = true
      else if (checker.isArrayType(one)) {
        const of = inList ? '' : kindOf(checker.getTypeArguments(one)[0], less, true)
        if (of.startsWith('e:')) found.list = of.slice(2)
        else found.l = true
      } else if (flags & ts.TypeFlags.Object) found.o = true
      else found.any = true
    }
    if (found.any) return '*'
    const words = [...found.words].filter((word) => !less.includes(word)).join('|')
    const parts = [found.n && 'n', found.b && 'b', found.s && 's', found.f && 'f', found.o && 'o', found.l && 'l']
    parts.push(found.list && `a:${found.list}`, words && !found.s && `e:${words}`)
    return parts.filter(Boolean).join(',') || '*'
  }

  /** A type as the SDK's source writes it, for the guide; `Prop<T>` is said as T. */
  const written = (node) => {
    const source = node?.getText().replace(/\s+/g, ' ') ?? ''
    return source.replace(/^Prop<(.*)>$/, '$1')
  }

  const fileOf = (declared) => declared?.getSourceFile().fileName ?? ''
  const isOfSdk = (declared) => fileOf(declared).includes('/packages/native-ui/src/')
  const isOwn = (declared) => isOfSdk(declared) || fileOf(declared).startsWith(`${here}src/`)

  /** A function or a value of the SDK, without what is inside it. */
  const signed = (name, symbol) => {
    const type = checker.getTypeOfSymbol(symbol)
    const says = text(symbol)
    const flags = ts.TypeFormatFlags.NoTruncation
    return `${says && `// ${says}\n`}const ${name}: ${checker.typeToString(type, undefined, flags)}`
  }

  const names = { values: [], types: [] }
  const components = {}
  const propsLeftOut = propsNotHad(catalog)
  /** What a widget doesn't have, with what the agent does instead: what the SDK exports, and props. */
  const leftOut = { ...propsLeftOut }
  /** The SDK's own types that a prop names, as its source writes them. */
  const shapes = {}
  const index = checker.getSymbolAtLocation(program.getSourceFile(INDEX))
  for (const exported of checker.getExportsOfModule(index)) {
    const { name } = exported
    const symbol = exported.flags & ts.SymbolFlags.Alias ? checker.getAliasedSymbol(exported) : exported
    // Solid's `JSX` is a namespace of types, which counts as a value there.
    if (!(symbol.flags & ts.SymbolFlags.Value & ~ts.SymbolFlags.ValueModule)) {
      names.types.push(name)
      const [declared] = symbol.declarations ?? []
      if (!isOwn(declared) || name.endsWith('Props')) continue
      const type = checker.getDeclaredTypeOfSymbol(symbol)
      // A list of words is written in the source as a lookup in another list.
      if (type.isUnion() && type.types.every((one) => one.isStringLiteral()))
        shapes[name] = `type ${name} = ${type.types.map((one) => `'${one.value}'`).join(' | ')}`
      else if (ts.isInterfaceDeclaration(declared) || ts.isTypeAliasDeclaration(declared))
        shapes[name] = declared.getText().replace(/^export /, '')
      continue
    }
    const [declared] = symbol.declarations ?? []
    const why = isOfSdk(declared) && whyNot(name)
    if (why) {
      leftOut[name] = why
      continue
    }
    names.values.push(name)
    if (!/^[A-Z][A-Za-z]*[a-z]/.test(name)) {
      if (isOwn(declared)) shapes[name] = signed(name, symbol)
      continue
    }
    const [signature] = checker.getSignaturesOfType(checker.getTypeOfSymbol(symbol), ts.SignatureKind.Call)
    const taken = signature?.getParameters()[0]
    if (!taken) continue
    const type = checker.getTypeOfSymbol(taken)
    const props = {}
    for (const prop of type.getProperties()) {
      if (prop.name in propsLeftOut || `${name}.${prop.name}` in propsLeftOut) continue
      const needed = prop.flags & ts.SymbolFlags.Optional ? '' : '!'
      props[prop.name] = [
        needed + kindOf(checker.getTypeOfSymbol(prop), WORDS_LEFT_OUT[name]?.[prop.name]),
        written(prop.valueDeclaration?.type) || checker.typeToString(checker.getTypeOfSymbol(prop)),
        text(prop),
      ]
    }
    const about = text(type.aliasSymbol ?? type.symbol ?? taken) || text(symbol)
    components[name] = { about, props }
  }
  return {
    since: { least: LEAST, later: laterOf({ SINCE, components }) },
    values: names.values.sort(),
    types: names.types.sort(),
    left_out: leftOut,
    components,
    shapes,
    icons: catalog.icons.names,
  }
}

/** The SDK as one script, which leaves what the compiled widgets take on `$sdk`. */
async function bundle(values) {
  const contents = `
import { ${values.join(', ')} } from './src/index.ts'
import * as renderer from '@iii-dev/native-ui/renderer'
import { show } from './src/show.ts'
import * as solid from 'solid-js'
import * as store from 'solid-js/store'
globalThis.$sdk = {
  '@iii-dev/native-ui': { ${values.join(', ')} },
  '@iii-dev/native-ui/renderer': renderer,
  'solid-js': solid,
  'solid-js/store': store,
  show,
}`
  const { outputFiles } = await esbuild.build({
    stdin: { contents, resolveDir: here, loader: 'ts' },
    bundle: true,
    write: false,
    format: 'iife',
    target: 'es2020',
    platform: 'neutral',
    conditions: ['browser', 'production'],
    mainFields: ['module', 'main'],
    minify: true,
    legalComments: 'none',
    logLevel: 'error',
    define: { 'process.env.NODE_ENV': '"production"', __IIIUI_NS__: JSON.stringify(NS) },
    plugins: [nativeUiPlugin()],
  })
  return outputFiles[0].text
}

const known = readTypes(await readSince())
const sdk = await bundle(known.values)
mkdirSync(`${here}dist`, { recursive: true })
writeFileSync(`${here}dist/sdk.js`, sdk)
writeFileSync(`${here}dist/sdk.json`, JSON.stringify(known))
console.log(
  `dist/sdk.js: ${sdk.length} bytes; dist/sdk.json: ${Object.keys(known.components).length} components, ` +
    `${known.values.length} values, ${known.types.length} types`,
)
