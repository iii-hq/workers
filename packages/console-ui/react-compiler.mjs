/**
 * The React Compiler for a worker's page (`reactCompiler` in buildWorkerUi).
 *
 * It compiles only files under the worker's own `ui/`, all of them or those
 * under the paths in `files`: packages a page imports were not checked for it.
 */

import { readFile, realpath } from 'node:fs/promises'
import { basename, isAbsolute, relative, resolve, sep } from 'node:path'

// What `react/compiler-runtime` does, on the console's own React. The import
// map of consoles already released has no entry for that module. The `react`
// shim leaves this name out of its named exports, so read the default one.
const RUNTIME_SOURCE = `import React from 'react'
export const c = (size) => React.__CLIENT_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE.H.useMemoCache(size)`

async function loadCompiler() {
  try {
    return (await import('oxc-transform-react')).transform
  } catch (cause) {
    throw new Error(
      `[worker-ui] reactCompiler needs the package oxc-transform-react, which did not load (${cause.message}). Add it: pnpm add -D oxc-transform-react@~0.156.0`,
      { cause },
    )
  }
}

/**
 * `plugin` for esbuild, and `report({ known })` for after a build: it says how
 * many places the compiler left out and throws when there are more than
 * `known`. The compiler itself says nothing about them. It throws as well when
 * nothing was compiled: the option would only look as if it were on.
 */
export async function workerUiReactCompiler({ root, files = ['.'], sourcemap = false }) {
  const transform = await loadCompiler()
  // esbuild hands over real paths; `root` may go through a symlink.
  const own = await realpath(root)
  const wanted = files.map((file) => resolve(own, file))
  const inside = (path, dir) => {
    const way = relative(dir, path)
    return way !== '..' && !way.startsWith(`..${sep}`) && !isAbsolute(way)
  }
  const leftOut = new Map()
  let compiled = 0

  const plugin = {
    name: 'worker-ui-react-compiler',
    setup(build) {
      build.onStart(() => {
        leftOut.clear()
        compiled = 0
      })
      build.onResolve({ filter: /^react\/compiler-runtime$/ }, ({ path }) => ({ path, namespace: 'worker-ui' }))
      build.onLoad({ filter: /.*/, namespace: 'worker-ui' }, () => ({ contents: RUNTIME_SOURCE, loader: 'js', resolveDir: root }))
      build.onLoad({ filter: /\.tsx?$/ }, async ({ path }) => {
        if (!inside(path, own) || path.includes(`${sep}node_modules${sep}`)) return
        if (!wanted.some((file) => inside(path, file))) return
        const source = await readFile(path, 'utf8')
        if (path.endsWith('.ts') && !/\buse[A-Z]/.test(source)) return
        const { code, map, errors, fatal } = await transform(path, source, {
          sourcemap,
          jsx: { runtime: 'automatic', development: false, refresh: false },
          reactCompiler: { reportDiagnostics: true },
        })
        compiled++
        if (errors.length > 0) leftOut.set(relative(own, path), errors)
        // Not readable: esbuild says so itself, with the place.
        if (fatal) return
        // `ts`, so a type exported again without `type` is still let go.
        if (!map) return { contents: code, loader: 'ts' }
        // esbuild reads `sources` as next to the file.
        const inline = Buffer.from(JSON.stringify({ ...map, sources: [basename(path)] })).toString('base64')
        return { contents: `${code}\n//# sourceMappingURL=data:application/json;base64,${inline}`, loader: 'ts' }
      })
    },
  }

  function report({ known } = {}) {
    if (compiled === 0) {
      throw new Error(`[worker-ui] React Compiler: no file was compiled. Look at reactCompiler.files, and at how the path to ${root} is written (upper and lower case)`)
    }
    const files = [...leftOut].sort(([a], [b]) => a.localeCompare(b))
    const count = files.reduce((n, [, errors]) => n + errors.length, 0)
    const list = files.map(([file, errors]) => `${file} ${errors.length}`).join(', ')
    console.warn(`[worker-ui] React Compiler: ${count} place(s) left out${count ? ` (${list})` : ''}`)
    if (known === undefined || count === known) return count
    if (count < known) {
      console.warn(`[worker-ui] React Compiler: lower reactCompiler.leftOut in build.mjs to ${count}`)
      return count
    }
    const reasons = files.flatMap(([, errors]) => errors.map((error) => error.codeframe ?? error.message))
    throw new Error(
      `${reasons.join('\n')}\n[worker-ui] React Compiler: ${count} place(s) left out, ${known} known. Fix the new one instead of raising reactCompiler.leftOut.`,
    )
  }

  return { plugin, report }
}
