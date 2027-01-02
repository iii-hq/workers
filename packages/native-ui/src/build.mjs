/**
 * buildNativeUi: a worker's native app (TSX) → one IIFE bundle the iii app
 * evaluates in its QuickJS VM (design §10.5).
 *
 *   esbuild (bundle, iife, es2020, platform neutral, browser + production
 *   conditions, minified) with every .tsx/.jsx going through babel
 *   (babel-preset-solid in universal mode against
 *   @iii-dev/native-ui/renderer, then @babel/preset-typescript);
 *   then the size limits of catalog.json (warn above 128 KiB, fail above
 *   256 KiB, or above the app's own `failBytes`) and a smoke run in the test
 *   harness: the bundle evaluates without a DOM, sends `ready` with a `root`
 *   page within the load budget, and mounts `root` without an error.
 *
 * `dropTestTags: true` leaves the tags of what only shows something out of
 * the bundle (a list also names the app's own components that do), and `shortChildren: true` writes every component's children,
 * a choice between two values and the letters outside ASCII in fewer bytes,
 * for an app close to its limit. With either, the smoke run
 * checks the icon of each widget and the bundle doesn't carry the
 * catalogue's names: a name no host has fails the build.
 * `dropUnusedTypes: true` leaves out the catalogue's tables of the
 * components that aren't in the bundle (unused-types.mjs).
 * `shareStrings: true` writes each string that is there many times once
 * (shared-strings.mjs).
 *
 * What only some apps use of the `iii` object, the person's files
 * (`iii.files`), is in the bundle only when the app has the words for it.
 * `dropFiles: true` is for one that has them for something else.
 *
 * The bundle is written only after it passes, atomically (a temp file and a
 * rename), so the worker's III_<NS>_NATIVE_UI_WATCH poller never serves a
 * broken or half-written file. `watch: true` keeps rebuilding.
 */

import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { types as t, transformAsync, transformFromAstAsync } from '@babel/core'
import tsPreset from '@babel/preset-typescript'
import solidPreset from 'babel-preset-solid'
import esbuild from 'esbuild'
import { checkShared, shareStrings as shared } from './shared-strings.mjs'
import { createTestHost } from './testing/index.mjs'
import { byNamePlugin, lookForNames, tiedSources } from './unused-types.mjs'

const pkgRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const catalog = JSON.parse(readFileSync(join(pkgRoot, 'catalog.json'), 'utf8'))
const knownIcons = new Set(catalog.icons.names)

/** A worker namespace (`browser`), as the app accepts it (design §2.2). */
export const NS_PATTERN = /^[a-z0-9][a-z0-9_-]{0,63}$/

/**
 * What only shows something: nobody types in it or scrolls it, and a press
 * needs an `on…`. Not here, so their tags stay: what takes a hand by itself
 * (Scroll, List, TextField, CodeView, Video…), and what a host may name for
 * assistive technology by its tag when the app gave it no `a11yLabel`
 * (Image, the charts and gauges).
 */
const SHOWS = new Set([
  'Badge',
  'Box',
  'Card',
  'Column',
  'Divider',
  'EmptyState',
  'Icon',
  'Row',
  'Spacer',
  'Spinner',
  'StatusDot',
  'StatusPanel',
  'Text',
  'Timestamp',
])

/** The SDK's component behind a JSX name, whatever the file calls it; null for the app's own and for a member (`Ui.Text`). */
function sdkName(path) {
  const { node } = path.get('name')
  if (node.type !== 'JSXIdentifier') return null
  const binding = path.scope.getBinding(node.name)
  if (!binding?.path.isImportSpecifier() || binding.path.parent.source.value !== '@iii-dev/native-ui') return null
  const { imported } = binding.path.node
  return imported.name ?? imported.value
}

/**
 * The Babel plugin behind `dropTestTags`: takes `testTag` off an SDK element
 * of `SHOWS` that listens to nothing. A spread may carry a handler, so an
 * element with one keeps its tag; so does an app's own component, which
 * hands it on to an element this plugin sees by itself, unless the app says
 * that it only shows something (`own`).
 */
function dropTestTagsPlugin(_, { own }) {
  const shows = (path) => {
    const name = sdkName(path)
    return name ? SHOWS.has(name) : own.includes(path.node.name.name)
  }
  return {
    name: 'iii-native-ui-drop-test-tags',
    visitor: {
      // All at once, before the preset turns the JSX into calls.
      Program(program) {
        program.traverse({
          JSXOpeningElement(path) {
            const { attributes } = path.node
            if (attributes.some((a) => a.type === 'JSXSpreadAttribute' || /^on[A-Z]/.test(a.name.name))) return
            if (!shows(path)) return
            path.node.attributes = attributes.filter((a) => a.name.name !== 'testTag')
          },
        })
      },
    },
  }
}

const RENDERER = '@iii-dev/native-ui/renderer'
const GETTERS = '@iii-dev/native-ui/getters'
const SDK = ['@iii-dev/native-ui', RENDERER, GETTERS]
/** Whether a getter's own body reads what an arrow function would take from around it. */
function readsItsOwn(getter) {
  let own = false
  const found = (path) => {
    own = true
    path.stop()
  }
  getter.get('body').traverse({
    ThisExpression: found,
    Super: found,
    MetaProperty: found,
    Identifier: (path) => path.node.name === 'arguments' && found(path),
    // A function in there has its own.
    Function: (path) => !path.isArrowFunctionExpression() && path.skip(),
  })
  return own
}

/** What a getter of the shape Solid writes returns, `get a() { return x }`; null for any other. */
function returnedBy(prop) {
  if (!prop?.isObjectMethod({ kind: 'get', computed: false })) return null
  const [only, more] = prop.node.body.body
  return more || only?.type !== 'ReturnStatement' || !only.argument || readsItsOwn(prop) ? null : only.argument
}
const nameOf = ({ node }) => (node.computed ? null : (node.key?.name ?? node.key?.value ?? null))

/**
 * The Babel plugin behind `shortChildren`, run on what Solid's preset made of
 * the JSX: `createComponent(C, { a, get children() { return x } })` becomes
 * `createParent(C, { a }, () => x)`, which defines that getter, and
 * `createComponent(C, { a, get b() { return x } })` becomes
 * `createGetters(C, { b: () => x }, { a })` (both of getters.ts). Only what JSX made:
 * a call the app wrote by itself stays. Beside a spread the props are
 * `mergeProps(…)`, whose order says which one wins, and stay; so do props of
 * which two have one name.
 */
function shortChildrenPlugin() {
  return {
    name: 'iii-native-ui-short-children',
    visitor: {
      Program(program) {
        // Solid's preset imports each thing it needs by itself.
        const imported = program.node.body
          .filter((n) => n.type === 'ImportDeclaration' && n.source.value === RENDERER)
          .flatMap((n) => n.specifiers)
        const create = imported.find((s) => s.imported?.name === 'createComponent')?.local.name
        if (!create) return
        /** The function that is called instead, imported once somebody does. */
        const instead = (name, from) => {
          const local = program.scope.generateUidIdentifier(`$${name}`)
          let used = false
          return () => {
            if (!used) {
              const specifier = t.importSpecifier(local, t.identifier(name))
              program.unshiftContainer('body', t.importDeclaration([specifier], t.stringLiteral(from)))
              used = true
            }
            return t.cloneNode(local)
          }
        }
        const parent = instead('createParent', GETTERS)
        const getters = instead('createGetters', GETTERS)
        program.traverse({
          CallExpression(path) {
            const { callee, arguments: args } = path.node
            if (callee.name !== create || path.scope.getBinding(create)?.scope !== program.scope) return
            if (args.length !== 2 || args[1].type !== 'ObjectExpression') return
            const props = path.get('arguments.1.properties')
            const names = props.map(nameOf)
            const one = new Set(names).size === names.length && !names.includes(null) && !names.includes('__proto__')
            const lazy = one ? props.filter((p) => returnedBy(p)) : []
            if (lazy.some((p) => nameOf(p) !== 'children')) {
              const made = lazy.map((p) =>
                t.objectProperty(t.cloneNode(p.node.key), t.arrowFunctionExpression([], returnedBy(p))),
              )
              for (const p of lazy) p.remove()
              path.node.callee = getters()
              path.node.arguments = [args[0], t.objectExpression(made), ...(args[1].properties.length ? [args[1]] : [])]
              return
            }
            // Only where it comes last, as Solid writes it, so that the props keep their order.
            const last = props.at(-1)
            const child = last && nameOf(last) === 'children' ? returnedBy(last) : null
            if (!child) return
            last.remove()
            path.node.callee = parent()
            args.push(t.arrowFunctionExpression([], child))
          },
        })
      },
    },
  }
}

/** Whether it is a value and nothing else, written out: no element, and nothing that may give one. */
function isPlainValue(node) {
  if (t.isUnaryExpression(node)) return isPlainValue(node.argument)
  if (t.isArrayExpression(node)) return node.elements.every(isPlainValue)
  if (t.isConditionalExpression(node)) return isPlainValue(node.consequent) && isPlainValue(node.alternate)
  // A template is text, whatever is in it.
  return t.isLiteral(node) ? !t.isRegExpLiteral(node) : t.isIdentifier(node, { name: 'undefined' })
}

/**
 * The other half of `shortChildren`: `a() ? 8 : 16` in JSX becomes
 * `memo(() => !!a())() ? 8 : 16`, so that an element isn't made again while
 * the answer stays the same. Between two values there is nothing to make:
 * it goes back to what was written.
 */
function plainChoicesPlugin() {
  return {
    name: 'iii-native-ui-plain-choices',
    visitor: {
      Program(program) {
        const memo = program.node.body
          .filter((n) => n.type === 'ImportDeclaration' && n.source.value === RENDERER)
          .flatMap((n) => n.specifiers)
          .find((s) => s.imported?.name === 'memo')?.local.name
        if (!memo) return
        program.traverse({
          ConditionalExpression({ node, scope }) {
            const { test, consequent, alternate } = node
            const made = t.isCallExpression(test) && !test.arguments.length ? test.callee : null
            if (!t.isCallExpression(made) || !t.isIdentifier(made.callee, { name: memo })) return
            if (scope.getBinding(memo)?.scope !== program.scope) return
            const [asked] = made.arguments
            if (!t.isArrowFunctionExpression(asked) || t.isBlockStatement(asked.body)) return
            if (!isPlainValue(consequent) || !isPlainValue(alternate)) return
            const not = (n) => t.isUnaryExpression(n, { operator: '!' })
            const said = asked.body
            node.test = not(said) && not(said.argument) ? said.argument.argument : said
          },
        })
      },
    },
  }
}

/**
 * widget.ts without its look at the icon of each widget, and so a bundle
 * without the catalogue's names. The part is marked by comments, and not by
 * a flag in the code: esbuild gives its short names by how often each letter
 * is in the sources, so that a flag would rename things in every bundle.
 * A checkout on Windows ends its lines with \r\n.
 */
function withoutIconNames(source) {
  const rest = source.replace(/^ *\/\/ <icon names>[\s\S]*?\/\/ <\/icon names>\r?\n/m, '')
  if (rest === source) throw new Error('widget.ts has no <icon names> part')
  return rest
}

/** The app and the packages it uses as one text, without the SDK; null when it doesn't build: the build itself says why. */
async function ownCode(options) {
  try {
    const { outputFiles } = await esbuild.build({
      ...options,
      ...{ plugins: [], external: [...SDK, 'solid-js'], jsx: 'preserve' },
      ...{ write: false, minify: false, legalComments: 'none', logLevel: 'silent' },
    })
    return outputFiles.map(({ text }) => text).join('\n')
  } catch {
    return null
  }
}

/**
 * Whether the app may ask for the person's files. Nobody calls `iii.files.pick` without writing `files` and `pick`
 * somewhere, nor takes them in a MessageField without `takesFiles`, so a bundle without those can do without that part;
 * one that has them for something else keeps it, unless it says so (`dropFiles`).
 */
const mayPickFiles = (code) =>
  code === null || (/\bfiles\b/.test(code) && /\bpick\b/.test(code)) || /\btakesFiles\b/.test(code)

/** `.name`, `?.name`, `['name']`, as far as the name. */
const INTO = String.raw`(?:\s*\??\.\s*|\s*(?:\?\.\s*)?\[\s*["'\x60])`
/** What is written to ask for them, and for nothing else: `iii.files`, `{ files } = iii`, `files.pick`, or `takesFiles`. */
const PICKS_FILES = new RegExp(
  [
    String.raw`\biii${INTO}files\b`,
    String.raw`\bfiles\b[^;={}]*\}\s*=\s*iii\b`,
    String.raw`\btakesFiles\b`,
    String.raw`\bfiles(?:["'\x60]\s*\])?${INTO}pick\b`,
  ].join('|'),
)

/** iii.ts without `iii.files`: its parts are marked by comments, as the icons' names in widget.ts. */
function withoutFiles(source) {
  const parts = /^ *\/\/ <files>[\s\S]*?\/\/ <\/files>\r?\n/gm
  if (source.match(parts)?.length !== 2) throw new Error('iii.ts has not the two <files> parts')
  return `${source.replace(parts, '')}\nexport const pickedFile = (told) => told\n`
}

/**
 * The esbuild plugin of the build: JSX through babel-preset-solid
 * (universal) and the SDK's own modules resolved from this package, so a
 * bundle always holds one renderer and one solid-js. `context`: whether the
 * bundle has what a widget of the Context needs, asked at each build.
 */
export function nativeUiPlugin({
  dropTestTags = false,
  shortChildren = false,
  dropUnusedTypes = false,
  checkIcons = false,
  context = () => true,
  dropUnusedFiles = false,
  dropFiles = false,
} = {}) {
  return {
    name: 'iii-native-ui',
    setup(build) {
      build.onResolve({ filter: /^\.\/context$/ }, (args) => {
        if (args.resolveDir !== join(pkgRoot, 'src') || context()) return null
        return { path: join(pkgRoot, 'src', 'no-context.ts') }
      })
      build.onResolve({ filter: /^@iii-dev\/native-ui(\/renderer|\/getters)?$/ }, (args) => ({
        path: join(pkgRoot, 'src', `${/\/(renderer|getters)$/.exec(args.path)?.[1] ?? 'index'}.ts`),
      }))
      const src = join(pkgRoot, 'src')
      let tied = null
      if (dropUnusedTypes) {
        build.onStart(async () => {
          tied ??= await tiedSources(src, (file) => readFile(file, 'utf8'))
        })
        build.onLoad({ filter: /\.[cm]?[jt]s$/ }, async (args) => {
          if (tied.has(args.path)) return { contents: tied.get(args.path), loader: 'ts' }
          if (!args.path.startsWith(join(src, '/'))) await lookForNames(args.path, await readFile(args.path, 'utf8'))
          return null
        })
      }
      if (checkIcons) {
        build.onLoad({ filter: /[\\/]widget\.ts$/ }, async (args) => {
          if (args.path !== join(pkgRoot, 'src', 'widget.ts')) return null
          return { contents: withoutIconNames(await readFile(args.path, 'utf8')), loader: 'ts' }
        })
      }
      if (dropUnusedFiles || dropFiles) {
        let used = true
        // Each time, as the app may begin to ask for them while it is watched.
        build.onStart(async () => {
          const code = await ownCode(build.initialOptions)
          used = !dropFiles && mayPickFiles(code)
          if (!dropFiles || !PICKS_FILES.test(code ?? '')) return null
          return {
            errors: [
              { text: 'dropFiles: this app asks for the person’s files (iii.files). Build it without dropFiles' },
            ],
          }
        })
        build.onLoad({ filter: /[\\/]iii\.ts$/ }, async (args) => {
          if (used || args.path !== join(src, 'iii.ts')) return null
          return { contents: withoutFiles(await readFile(args.path, 'utf8')), loader: 'ts' }
        })
      }
      build.onLoad({ filter: /\.[jt]sx$/ }, async (args) => {
        const source = tied?.get(args.path) ?? (await readFile(args.path, 'utf8'))
        const plain = { filename: args.path, babelrc: false, configFile: false, sourceMaps: false }
        let out = await transformAsync(source, {
          ...plain,
          ast: shortChildren || dropUnusedTypes,
          plugins: dropTestTags ? [[dropTestTagsPlugin, { own: dropTestTags === true ? [] : dropTestTags }]] : [],
          presets: [
            [solidPreset, { generate: 'universal', moduleName: RENDERER }],
            [tsPreset, { isTSX: true, allExtensions: true }],
          ],
        })
        const more = [
          ...(dropUnusedTypes ? [byNamePlugin] : []),
          ...(shortChildren ? [plainChoicesPlugin, shortChildrenPlugin] : []),
        ]
        if (more.length && out?.ast) out = await transformFromAstAsync(out.ast, out.code, { ...plain, plugins: more })
        return { contents: out?.code ?? '', loader: 'js', resolveDir: dirname(args.path) }
      })
    },
  }
}

function esbuildOptions({ entry, ns, minify, checkIcons, ...asked }) {
  return {
    entryPoints: [entry],
    bundle: true,
    write: false,
    outfile: 'native.js',
    format: 'iife',
    target: 'es2020',
    platform: 'neutral',
    conditions: ['browser', 'production'],
    mainFields: ['module', 'main'],
    minify,
    // A letter outside ASCII is 2 or 3 bytes as itself, and 6 as `\u2019`.
    ...(asked.shortChildren ? { charset: 'utf8' } : {}),
    define: { 'process.env.NODE_ENV': '"production"', __IIIUI_NS__: JSON.stringify(ns) },
    legalComments: 'none',
    logLevel: 'silent',
    plugins: [nativeUiPlugin({ ...asked, checkIcons, dropUnusedFiles: true })],
  }
}

/** Where a build fails: at the usual limit, or at the one a bigger app asks for, up to what the iii app takes. */
function failLimit(failBytes = catalog.limits.bundleFailBytes) {
  if (!Number.isInteger(failBytes) || failBytes <= 0) {
    throw new Error(`failBytes must be a whole number of bytes above 0, got ${JSON.stringify(failBytes)}`)
  }
  if (failBytes > catalog.limits.maxBundleBytes) {
    throw new Error(
      `failBytes is ${kib(failBytes)}, above the ${kib(catalog.limits.maxBundleBytes)} the iii app takes (catalog.json limits.maxBundleBytes)`,
    )
  }
  return failBytes
}

/**
 * Size limits and the smoke run; throws with the reason when the bundle must
 * not ship. `checkIcons`: also when a widget's icon isn't in the catalogue,
 * for a bundle that doesn't look at that itself.
 */
export async function checkBundle(source, { ns, smoke = true, failBytes, checkIcons = false } = {}) {
  const bytes = Buffer.byteLength(source, 'utf8')
  const warnings = []
  const usual = catalog.limits.bundleFailBytes
  const limit = failLimit(failBytes)
  if (bytes > limit) {
    throw new Error(
      `the bundle is ${kib(bytes)}, above the ${kib(limit)} limit (${failBytes === undefined ? 'catalog.json limits.bundleFailBytes' : "the build's failBytes"})`,
    )
  }
  if (bytes > catalog.limits.bundleWarnBytes) {
    warnings.push(`the bundle is ${kib(bytes)}, above ${kib(catalog.limits.bundleWarnBytes)} (limits.bundleWarnBytes)`)
  }
  if (bytes > usual) {
    warnings.push(
      `the bundle is ${kib(bytes)}, ${kib(bytes - usual)} over the usual ${kib(usual)} limit; this app's own is ${kib(limit)} (failBytes)`,
    )
  }
  let ready = null
  if (smoke) {
    const host = await createTestHost({ bundle: source, ns, strict: true })
    try {
      ready = host.ready
      if (!ready.pages.some((p) => p.name === catalog.protocol.rootPage)) throw new Error('ready has no "root" page')
      await host.mount('root', {})
      const errors = host.errors.filter((e) => e.fatal)
      if (errors.length) throw new Error(`mounting "root" failed: ${errors[0].message}`)
      if (!host.roots.get(1)) throw new Error('mounting "root" rendered nothing')
      const beside = (ready.widgets ?? []).filter((w) => w.context).map((w) => w.id)
      if (beside.length > catalog.limits.maxContextWidgets) {
        throw new Error(
          `at most ${catalog.limits.maxContextWidgets} widgets for the Context, got ${beside.length}: ${beside.join(', ')}`,
        )
      }
      // Each widget at its default size and parameters, in a cell of a phone's size.
      for (const w of ready.widgets ?? []) {
        if (checkIcons && !knownIcons.has(w.icon)) {
          throw new Error(
            `widget "${w.id}" icon "${w.icon}" is not in the catalogue's icons; hosts draw a neutral square`,
          )
        }
        // One that only stands beside a conversation, there: with nothing known its words may be all it has.
        const inst = w.size
          ? await host.mountWidget(w.id, {}, { size: w.size, w: 170 * (w.size === 'S' ? 1 : 2), h: 120 })
          : await host.mountContext(w.id, {})
        const failed = host.errors.filter((e) => e.fatal)
        if (failed.length) throw new Error(`mounting widget "${w.id}" failed: ${failed[0].message}`)
        if (!host.roots.get(inst)) throw new Error(`mounting widget "${w.id}" rendered nothing`)
      }
    } finally {
      host.dispose()
    }
  }
  return { bytes, warnings, ready }
}

const kib = (n) => `${(n / 1024).toFixed(1)} KiB`

async function writeAtomic(file, content) {
  await mkdir(dirname(file), { recursive: true })
  const tmp = `${file}.${process.pid}.tmp`
  await writeFile(tmp, content)
  await rename(tmp, file)
}

/** `native.js` → `native.widgets.json`: the widget declarations the worker's descriptor carries. */
export function widgetsFileOf(outfile) {
  return outfile.replace(/(\.[cm]?js)?$/, '.widgets.json')
}

/** `native.js` → `native.messages.json`: the message declarations the worker's descriptor carries. */
export function messagesFileOf(outfile) {
  return outfile.replace(/(\.[cm]?js)?$/, '.messages.json')
}

/**
 * Builds `entry` into `outfile`; `failBytes` is the limit of an app that is
 * really bigger than `limits.bundleFailBytes`; `dropTestTags` leaves out
 * the tags of what only shows something; `shortChildren` writes children in
 * fewer bytes; `dropUnusedTypes` leaves out the tables of the components
 * that aren't in it; `shareStrings` writes a string that is there many
 * times once; `dropFiles` leaves `iii.files` out. Resolves with
 * `{ outfile, bytes, sha256, warnings, ready, widgets, widgetsFile,
 * messages, messagesFile }`; in
 * watch mode, with `{ stop() }` after the first build, and rebuilds on
 * every change. When the app declares widgets (and the smoke run read
 * them), their declarations go in `widgetsFile` next to the bundle, for
 * the worker's descriptor (`NativeUi::widgets` in the Rust crate); without
 * widgets that file is removed. Its messages go in `messagesFile` in the
 * same way (`NativeUi::messages`).
 */
export async function buildNativeUi({
  entry,
  outfile,
  ns,
  minify = true,
  smoke = true,
  failBytes,
  dropTestTags = false,
  shortChildren = false,
  dropUnusedTypes = false,
  shareStrings = false,
  dropFiles = false,
  watch = false,
  log = console,
}) {
  if (!entry || !outfile) throw new Error('buildNativeUi needs entry and outfile')
  if (typeof ns !== 'string' || !NS_PATTERN.test(ns)) {
    throw new Error(
      `buildNativeUi: ns must match ${NS_PATTERN} (the worker's function prefix), got ${JSON.stringify(ns)}`,
    )
  }
  failLimit(failBytes)
  const target = resolve(outfile)
  // Only the smoke run can tell: without it the bundle keeps the names, and looks by itself.
  const checkIcons = smoke && (dropTestTags || shortChildren)
  // What a widget of the Context needs is 3 KiB, so it comes in once the smoke run finds one.
  let context = !smoke
  const options = esbuildOptions({
    entry: resolve(entry),
    ns,
    minify,
    checkIcons,
    dropTestTags,
    shortChildren,
    dropUnusedTypes,
    dropFiles,
    context: () => context,
  })
  /** Whether that is why it failed: what is built from then on has it. */
  const wantsContext = (err) => {
    if (context || !String(err?.message).includes('no-context')) return false
    context = true
    return true
  }

  const finish = async (result) => {
    if (result.errors.length) throw new Error(result.errors.map((e) => e.text).join('\n'))
    const made = result.outputFiles[0].text
    const { source, names } = shareStrings ? shared(made) : { source: made }
    if (names) checkShared(made, source, names)
    const { bytes, warnings, ready } = await checkBundle(source, { ns, smoke, failBytes, checkIcons })
    await writeAtomic(target, source)
    const widgets = ready?.widgets ?? []
    const messages = ready?.messages ?? []
    /** Writes `list` beside the bundle, or takes its file away; without the smoke run nobody knows, and it stays. */
    const beside = async (file, list) => {
      if (!ready) return null
      if (list.length) {
        await writeAtomic(file, `${JSON.stringify(list, null, 2)}\n`)
        return file
      }
      await rm(file, { force: true })
      return null
    }
    const widgetsFile = await beside(widgetsFileOf(target), widgets)
    const messagesFile = await beside(messagesFileOf(target), messages)
    const sha256 = createHash('sha256').update(source, 'utf8').digest('hex')
    for (const w of warnings) log.warn(`native-ui: ${w}`)
    return { outfile: target, bytes, sha256, warnings, ready, widgets, widgetsFile, messages, messagesFile }
  }

  if (!watch) {
    const first = await esbuild.build(options)
    return finish(first).catch(async (err) => {
      if (!wantsContext(err)) throw err
      return finish(await esbuild.build(options))
    })
  }

  const ctx = await esbuild.context({
    ...options,
    plugins: [
      ...options.plugins,
      {
        name: 'iii-native-ui-watch',
        setup(build) {
          build.onEnd(async (result) => {
            try {
              const out = await finish(result)
              log.info(`native-ui: built ${out.outfile} (${kib(out.bytes)}, sha256 ${out.sha256.slice(0, 12)})`)
            } catch (err) {
              // Not from in here: this build has to end first.
              if (wantsContext(err)) return void setTimeout(() => ctx.rebuild().catch(() => {}))
              log.error(`native-ui: build failed, ${target} unchanged: ${err.message}`)
            }
          })
        },
      },
    ],
  })
  await ctx.watch()
  return { stop: () => ctx.dispose() }
}
