/**
 * The build side of `pageFromModule`: `buildWorkerUi({ pageModules })` keeps a
 * page's body out of the startup script, and reloads the script when the body
 * changes.
 */

import { createHash } from 'node:crypto'
import { basename } from 'node:path'

/** This package's bundled helpers keep no state of their own, or keep it on `window`. */
const OWN_HELPERS = /(^|\/)(packages|@iii-dev)\/console-ui\//

/** `zod` for a file of an installed package, else the path from the `ui/` folder. */
function moduleName(input) {
  return /.*node_modules\/((?:@[^/]+\/)?[^/]+)/.exec(input)?.[1] ?? input
}

function modulesOf({ inputs }) {
  return new Set(
    Object.entries(inputs)
      // esbuild's own runtime is `<runtime>`; a re-exporting file adds 0 bytes.
      .filter(([input, { bytesInOutput }]) => bytesInOutput > 0 && !input.startsWith('<') && !OWN_HELPERS.test(input))
      .map(([input]) => moduleName(input)),
  )
}

/** Whether `text` is a script that loads the page body built as `body`. */
const loads = ([file, text], body, path) => file !== body && file.endsWith('.js') && text.includes(path)

/**
 * Every module that a page's body has in common with a script that loads it, or
 * with another body, and that `pageModules` does not list, one message per
 * bundle. Such a module is downloaded twice, and its state exists twice, where
 * the page had one copy before it was split. A script of its own, such as a
 * settings form, had its own copy all along.
 *
 * @param files `[[name, text], …]` of the built assets
 * @param options.outputs `metafile.outputs` of the build
 * @param options.pageModules `{ 'page-body.tsx': ['src/lib/rpc.ts', 'zod'] }`
 */
export function sharedModuleProblems(files, { scope, outputs, pageModules }) {
  const bundles = Object.entries(outputs)
    .filter(([file]) => file.endsWith('.js'))
    .map(([file, output]) => ({ file, entry: output.entryPoint, modules: modulesOf(output) }))
  return Object.entries(pageModules).flatMap(([entry, listed]) => {
    const body = bundles.find((bundle) => bundle.entry === entry)
    if (!body) return [`pageModules names ${entry}, which this build has no bundle for`]
    const path = `${scope}/${basename(body.file)}`
    const loaders = new Set(files.filter((file) => loads(file, body.file, path)).map(([file]) => file))
    const together = bundles.filter(({ file, entry: from }) => loaders.has(file) || Object.hasOwn(pageModules, from ?? ''))
    return together.flatMap((other) => {
      const both = [...body.modules].filter((name) => other !== body && other.modules.has(name) && !listed.includes(name))
      if (both.length === 0) return []
      return [
        `${other.file} and ${body.file} both contain:\n${both.map((name) => `  ${name}`).join('\n')}\n` +
          `The page belongs in ${entry} alone. List a module under pageModules only if it keeps no state: each bundle has its own copy.`,
      ]
    })
  })
}

/**
 * The scripts that load a page's body, with the body's hash as a last comment.
 * The ADE runs a script again only when its bytes change; without this, a
 * changed body would reach no page of an open tab.
 *
 * @param files `[[name, text], …]` of the built assets
 * @returns `{ stamped: [[name, text], …], problems: string[] }`
 */
export function stampPageModules(files, { scope, outputs, pageModules }) {
  const texts = new Map(files.map(([file, text]) => [file, text.replace(/(\n\/\/ page module .*)+\n?$/, '')]))
  const stamps = new Map()
  const problems = []
  for (const entry of Object.keys(pageModules)) {
    const body = [...texts.keys()].find((file) => outputs[file]?.entryPoint === entry)
    if (!body) continue // sharedModuleProblems reports it
    const path = `${scope}/${basename(body)}`
    const hash = createHash('sha256').update(texts.get(body)).digest('hex').slice(0, 16)
    const loaders = [...texts].filter((file) => loads(file, body, path))
    // Loaded by another body alone, a change would change that one's stamp and no script's.
    if (loaders.every(([file]) => Object.hasOwn(pageModules, outputs[file]?.entryPoint ?? ''))) problems.push(`no script loads ${path}: pass it to pageFromModule as a literal`)
    for (const [file] of loaders) {
      stamps.set(file, `${stamps.get(file) ?? ''}\n// page module ${path} ${hash}`)
    }
  }
  return { stamped: [...stamps].map(([file, stamp]) => [file, `${texts.get(file).trimEnd()}${stamp}\n`]), problems }
}
