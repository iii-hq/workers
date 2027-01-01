/**
 * TSX → a native-ui bundle, with no esbuild and no Node: what `buildNativeUi` does, for an app of one file,
 * where there is only a browser. The SDK (one renderer, one solid-js) is a script made once at build time
 * (runtime.ts) that leaves its modules in a global; the app goes through the same Babel presets as in
 * `buildNativeUi`, and its imports become reads of that global.
 *
 * Before that, the app's JSX is read against catalog.json: a component, an enum's value or an icon that isn't
 * there is said with its line, in words that whoever wrote the app (a person or a model) can act on.
 */

import { types as t, transformSync } from '@babel/core'
import tsPreset from '@babel/preset-typescript'
import solidPreset from 'babel-preset-solid'

/** The global of the SDK's script (runtime.ts). */
export const SDK_GLOBAL = '__III_NATIVE_UI__'
const APP = '@iii-dev/native-ui'
const RENDERER = '@iii-dev/native-ui/renderer'
const FILE = 'app.tsx'

/** The source could not become a bundle. `problems` are lines a model can act on. */
export class CompileError extends Error {
  constructor(problems) {
    super(problems.join('\n'))
    this.name = 'CompileError'
    this.problems = problems
  }
}

/** What an SDK component takes beyond its catalogue entry (list.ts, components.tsx). */
const EXTRA_PROPS = new Set(['children', 'ref', 'key', 'source', 'templates', 'template', 'each'])

const at = (node) => (node.loc ? `line ${node.loc.start.line}: ` : '')

/** `['a','b','c']` closest to `name`, for "did you mean". */
function closest(name, names) {
  const n = name.toLowerCase()
  const score = (c) => {
    const o = c.toLowerCase()
    if (o === n) return 0
    if (o.startsWith(n) || n.startsWith(o)) return 1
    if (o.includes(n) || n.includes(o)) return 2
    const parts = n.split(/[-_]/).filter((p) => p.length > 2)
    return parts.some((p) => o.includes(p)) ? 3 : 9
  }
  return names
    .map((c) => [score(c), c])
    .filter(([s]) => s < 9)
    .sort((a, b) => a[0] - b[0] || a[1].length - b[1].length)
    .slice(0, 4)
    .map(([, c]) => c)
}

const mean = (name, names) => {
  const near = closest(name, names)
  return near.length ? ` Did you mean ${near.map((n) => `"${n}"`).join(', ')}?` : ''
}

/** Reads the app's imports and JSX against the catalogue. Fills `errors` (it can't run) and `warnings` (it draws less). */
function checkPlugin(_, { catalog, sdkNames, errors, warnings }) {
  const types = new Map(catalog.types.map((type) => [type.name, type]))
  const icons = new Set(catalog.icons.names)
  const common = catalog.commonProps.map((p) => p.name)
  const sdk = new Set(sdkNames)
  const typeOf = (path) => {
    const { node } = path.get('name')
    if (node.type !== 'JSXIdentifier') return null
    const binding = path.scope.getBinding(node.name)
    if (!binding?.path.isImportSpecifier() || binding.path.parent.source.value !== APP) return null
    return types.get(binding.path.node.imported.name ?? binding.path.node.imported.value) ?? null
  }
  return {
    name: 'iii-native-ui-lab-check',
    visitor: {
      Program(program) {
        program.traverse({
          ImportDeclaration({ node }) {
            if (node.importKind === 'type') return
            if (node.source.value !== APP) {
              errors.push(`${at(node)}"${node.source.value}" can't be imported here: only "${APP}" is.`)
              return
            }
            for (const s of node.specifiers) {
              if (s.type !== 'ImportSpecifier') {
                errors.push(`${at(s)}import the names you use, as in import { Page, Text } from "${APP}".`)
                continue
              }
              const name = s.imported.name ?? s.imported.value
              if (s.importKind !== 'type' && !sdk.has(name) && !/^[A-Z]/.test(name)) {
                errors.push(`${at(s)}"${APP}" has no "${name}".${mean(name, sdkNames)}`)
              } else if (s.importKind !== 'type' && !sdk.has(name)) {
                // A type imported as a value is erased by TypeScript; one that is used as a value is not there.
                const binding = program.scope.getBinding(s.local.name)
                if (binding?.referencePaths.some((r) => r.isJSXIdentifier() || r.isIdentifier())) {
                  const used = binding.referencePaths.some(
                    (r) => !r.findParent((p) => p.isTSType() || p.isTSTypeAnnotation()),
                  )
                  if (used) errors.push(`${at(s)}"${APP}" has no "${name}".${mean(name, sdkNames)}`)
                }
              }
            }
          },
          JSXOpeningElement(path) {
            const { node } = path
            if (node.name.type === 'JSXIdentifier' && /^[a-z]/.test(node.name.name)) {
              errors.push(`${at(node)}<${node.name.name}> is HTML; a native app has only the components of "${APP}".`)
              return
            }
            if (node.name.type === 'JSXIdentifier' && !path.scope.hasBinding(node.name.name)) {
              errors.push(`${at(node)}<${node.name.name}> is not imported or defined.`)
              return
            }
            const type = typeOf(path)
            if (!type) return
            const props = new Map(type.props.map((p) => [p.name, p]))
            const slots = type.slots.map((s) => s.name)
            const events = type.events.map((e) => `on${e[0].toUpperCase()}${e.slice(1)}`)
            for (const a of node.attributes) {
              if (a.type !== 'JSXAttribute' || a.name.type !== 'JSXIdentifier') continue
              const name = a.name.name
              const spec = props.get(name)
              if (!spec && !common.includes(name) && !slots.includes(name) && !events.includes(name)) {
                if (!EXTRA_PROPS.has(name)) {
                  const all = [...props.keys(), ...slots, ...events, ...common]
                  warnings.push(`${at(a)}<${type.name}> has no "${name}".${mean(name, all)}`)
                }
                continue
              }
              const value = a.value?.type === 'StringLiteral' ? a.value.value : null
              if (value === null || !spec) continue
              const known = spec.enum ? catalog.enums[spec.enum] : null
              if (known && !known.includes(value)) {
                errors.push(`${at(a)}<${type.name} ${name}="${value}">: ${name} is one of ${known.join(', ')}.`)
              }
              if (name === 'icon' || (type.name === 'Icon' && name === 'name')) {
                if (value && !icons.has(value)) {
                  warnings.push(`${at(a)}no icon "${value}".${mean(value, catalog.icons.names)}`)
                }
              }
            }
          },
        })
      },
    },
  }
}

/** `import { a as b } from '…/native-ui'` → `const { a: b } = globalThis.__III_NATIVE_UI__.app`. */
function importsPlugin() {
  const member = (key) =>
    t.memberExpression(t.memberExpression(t.identifier('globalThis'), t.identifier(SDK_GLOBAL)), t.identifier(key))
  return {
    name: 'iii-native-ui-lab-imports',
    visitor: {
      ImportDeclaration(path) {
        const { source, specifiers } = path.node
        const key = source.value === RENDERER ? 'renderer' : 'app'
        if (!specifiers.length) return path.remove()
        path.replaceWith(
          t.variableDeclaration('const', [
            t.variableDeclarator(
              t.objectPattern(
                specifiers.map((s) => t.objectProperty(t.identifier(s.imported.name ?? s.imported.value), s.local)),
              ),
              member(key),
            ),
          ]),
        )
      },
      ExportNamedDeclaration(path) {
        if (path.node.declaration) path.replaceWith(path.node.declaration)
        else path.remove()
      },
      ExportDefaultDeclaration(path) {
        const { declaration } = path.node
        if (t.isFunctionDeclaration(declaration) || t.isClassDeclaration(declaration)) path.replaceWith(declaration)
        else path.remove()
      },
    },
  }
}

/** Babel's own message without the file and the code frame, which start with the line already. */
function plainMessage(err) {
  const text = err instanceof Error ? err.message : String(err)
  const line = err?.loc?.line
  const first = text
    .split('\n')[0]
    .replace(/^.*?app\.tsx: /, '')
    .replace(/ \(\d+:\d+\)$/, '')
  return line ? `line ${line}: ${first}` : first
}

/**
 * Compiles `source` into a bundle: `runtime` (the SDK's script, runtime.ts built for `ns`) and the app after it.
 * Throws a CompileError; otherwise `{ bundle, warnings }`.
 */
export function compileApp(source, { catalog, runtime, sdkNames }) {
  const errors = []
  const warnings = []
  const plain = { filename: FILE, babelrc: false, configFile: false, sourceMaps: false, compact: false }
  let code
  try {
    transformSync(source, {
      ...plain,
      ast: false,
      code: false,
      parserOpts: { plugins: ['typescript', 'jsx'] },
      plugins: [[checkPlugin, { catalog, sdkNames, errors, warnings }]],
    })
    if (!/\bdefineApp\s*\(/.test(source)) {
      errors.push('the app never calls defineApp({ catalog: 8, pages: { root: Root } }), so there is nothing to show.')
    }
    if (errors.length) throw new CompileError(errors)
    const js = transformSync(source, {
      ...plain,
      presets: [
        [solidPreset, { generate: 'universal', moduleName: RENDERER }],
        [tsPreset, { isTSX: true, allExtensions: true }],
      ],
    })
    code = transformSync(js.code, { ...plain, plugins: [importsPlugin] }).code
  } catch (err) {
    if (err instanceof CompileError) throw err
    throw Object.assign(new CompileError([plainMessage(err)]), { cause: err })
  }
  return { bundle: `${runtime}\n;(function () {\n'use strict'\n${code}\n})()\n`, warnings }
}
