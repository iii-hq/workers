/**
 * What `dropUnusedTypes` does to a build (build.mjs): a bundle carries the
 * catalogue's tables (a component's props with their tags, its slots, and
 * what each catalogue added to it) only of the components that are in it.
 *
 * In the sources they are one table by name, which no bundler can cut.
 * Here each goes beside the component it is of, in a call that esbuild drops
 * together with it: a component that is in the bundle, whatever way the app
 * came to it (JSX, a map, `import * as`), has its table. What is left is one
 * made by its name, `createElement('Video')`: the build fails, since the
 * page that does it would.
 */

import { join } from 'node:path'
import { types as t, transformAsync } from '@babel/core'
import tsPreset from '@babel/preset-typescript'
import esbuild from 'esbuild'

const RENDERER = '@iii-dev/native-ui/renderer'

/** `{ TYPES, SINCE }` of generated/catalog.ts, as they are. */
async function tablesOf(src) {
  const { outputFiles } = await esbuild.build({
    entryPoints: [join(src, 'generated', 'catalog.ts')],
    bundle: true,
    write: false,
    format: 'esm',
    logLevel: 'silent',
  })
  return import(`data:text/javascript;base64,${Buffer.from(outputFiles[0].text).toString('base64')}`)
}

/** `source` with `from` replaced; the build stops where the sources don't read as this file expects. */
function swap(source, from, to) {
  if (!from.test(source)) throw new Error(`dropUnusedTypes: nothing in the SDK's sources reads as ${from}`)
  return source.replace(from, () => to)
}

/** generated/catalog.ts with its tables empty, and `tie`, which a component calls with its own. */
const emptied = (source) =>
  [
    [
      /export const TYPES = \{\n[\s\S]*?\n\} as const satisfies Record<string, TypeSpec>\n/,
      'export const TYPES: Record<string, TypeSpec> = {}\n',
    ],
    [/^const ADDED\b[\s\S]*?\n\}\n/m, ''],
    [/^for \(const version in ADDED\) \{\n[\s\S]*?\n\}\n/m, ''],
  ].reduce((all, [from, to]) => swap(all, from, to), source) +
  `
/** Keeps the table of a component, and since which catalogue it, or a prop of it, is there; gives its name back. */
export const tie = (name: string, spec: TypeSpec, added?: Record<number, string>): string => {
  TYPES[name] = spec
  for (const version in added)
    for (const what of added[version].split(' ')) (SINCE as Record<string, number>)[name + what] = Number(version)
  return name
}
`

/** The files of the SDK that make components, and how they name one: \`make('Row')\` as it loads, \`createNode('List')\` as it is made. */
const MAKERS = ['components.tsx', 'list.ts']
const NAMED = /\b(make|makeText|dragged|placed|createNode)(<\w+>)?\('(\w+)'/g

/** Each SDK file that changes, by its path, with what it is instead. */
export async function tiedSources(src, read) {
  const { TYPES, SINCE } = await tablesOf(src)
  const added = {}
  for (const [what, version] of Object.entries(SINCE)) {
    const [, name, rest] = /^(\w+)(.*)$/.exec(what)
    const of = (added[name] ??= {})
    of[version] = version in of ? `${of[version]} ${rest}` : rest
  }
  const tied = new Set()
  const call = (name) => {
    if (!(name in TYPES)) throw new Error(`dropUnusedTypes: the SDK makes a ${name}, which isn't in the catalogue`)
    tied.add(name)
    return `/* @__PURE__ */ tie(${[name, TYPES[name], added[name]].map((v) => v && JSON.stringify(v)).filter(Boolean)})`
  }
  const out = new Map()
  for (const file of MAKERS) {
    const path = join(src, file)
    const apart = new Map()
    const body = (await read(path)).replace(NAMED, (_, maker, types = '', name) => {
      if (maker !== 'createNode') return `${maker}${types}(${call(name)}`
      if (!apart.has(name)) apart.set(name, call(name))
      return `${maker}(table${name}`
    })
    const tables = [...apart].map(([name, made]) => `const table${name} = ${made}\n`).join('')
    out.set(path, `import { tie } from './generated/catalog'\n${body}\n${tables}`)
  }
  const loose = [...Object.keys(TYPES), ...Object.keys(added)].filter((name) => !tied.has(name))
  if (loose.length) throw new Error(`dropUnusedTypes: no component of the SDK makes ${loose.join(', ')}`)
  const catalogue = join(src, 'generated', 'catalog.ts')
  return out.set(catalogue, emptied(await read(catalogue)))
}

/**
 * Stops at a component that is made by its name, in a file of the app or of
 * a package it uses. Runs on what Solid's preset made of the JSX too, where
 * a small letter is a name: `<video>`.
 */
export function byNamePlugin() {
  return {
    name: 'iii-native-ui-by-name',
    visitor: {
      Program(program, { filename }) {
        const stop = (path, what) => {
          const line = path.node.loc?.start.line
          throw new Error(
            `${what} (${filename}${line ? `:${line}` : ''}): with dropUnusedTypes a component is used by what it is, <Video> or a map of components, and never by its name`,
          )
        }
        const unseen = (path, code) => stop(path, `${code} makes a component by a name that the build can't see`)
        /** `path` is `createElement`, however it is written. */
        const element = (path) => {
          const { parentPath: call } = path
          if (!call.isCallExpression() || call.node.callee !== path.node) return unseen(path, 'createElement')
          const [name] = call.get('arguments')
          const said = name?.evaluate()
          if (said?.confident) stop(call, `${said.value} is made by its name`)
          unseen(call, `createElement(${name ?? ''})`)
        }
        const nameOf = (node) => node.name ?? node.value
        for (const path of program.get('body')) {
          const { node } = path
          if (node.source?.value !== RENDERER || node.importKind === 'type' || node.exportKind === 'type') continue
          if (path.isExportAllDeclaration()) unseen(path, 'export *')
          for (const s of path.get('specifiers')) {
            if (path.isExportDeclaration()) {
              if (!s.node.local || nameOf(s.node.local) === 'createElement') unseen(s, 'createElement')
              continue
            }
            const uses = program.scope.getBinding(s.node.local.name)?.referencePaths ?? []
            if (s.isImportSpecifier()) {
              if (nameOf(s.node.imported) === 'createElement') uses.forEach(element)
            } else
              for (const use of uses) {
                const member = use.parentPath
                const what = member.isMemberExpression() && use.key === 'object' ? member.get('property') : null
                if (!what || (member.node.computed && !what.isStringLiteral())) unseen(use, `${use.parentPath}`)
                if (nameOf(what.node) === 'createElement') element(member)
              }
          }
        }
        program.traverse({
          CallExpression(path) {
            const { callee, arguments: args } = path.node
            const loads = callee.type === 'Import' || t.isIdentifier(callee, { name: 'require' })
            if (loads && args[0]?.value === RENDERER) unseen(path, `${path}`)
          },
        })
      },
    },
  }
}

/** The same look at a file that isn't JSX; esbuild loads it by itself. */
export async function lookForNames(path, source) {
  if (!source.includes(RENDERER)) return
  await transformAsync(source, {
    filename: path,
    babelrc: false,
    configFile: false,
    code: false,
    plugins: [byNamePlugin],
    presets: [[tsPreset, { allExtensions: true }]],
  })
}
