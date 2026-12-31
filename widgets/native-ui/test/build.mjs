// A widget built as a worker's own screens are, with Babel: what the tests here
// run, and what tests/node/screens.mjs holds the worker's compiler to.
import { fileURLToPath } from 'node:url'
import { nativeUiPlugin } from '@iii-dev/native-ui/build'
import esbuild from 'esbuild'
import { LEAST } from '../src/since.mjs'

const src = fileURLToPath(new URL('../src/', import.meta.url))
const project = fileURLToPath(new URL('../', import.meta.url))

/** The script of the widget in `file`, whose default export is its component. */
export async function build(file, title = 'A widget', text = 'A widget in words') {
  const contents = `
import Main from ${JSON.stringify(file)}
import { show } from ${JSON.stringify(`${src}show.ts`)}
show(Main, ${JSON.stringify({ title, text, catalog: LEAST })})`
  /** What a widget imports is this project's SDK; what that one imports is the SDK's own. */
  const widgets = {
    name: 'widgets',
    setup(build) {
      build.onResolve({ filter: /^@iii-dev\/native-ui(\/renderer)?$/ }, ({ path, importer, kind }) => {
        if (importer !== file) return undefined
        if (path === '@iii-dev/native-ui') return { path: `${src}index.ts` }
        return build.resolve(path, { resolveDir: project, kind })
      })
    },
  }
  const { outputFiles } = await esbuild.build({
    stdin: { contents, resolveDir: project, loader: 'ts' },
    bundle: true,
    write: false,
    format: 'iife',
    target: 'es2020',
    platform: 'neutral',
    conditions: ['browser', 'production'],
    mainFields: ['module', 'main'],
    logLevel: 'error',
    define: { 'process.env.NODE_ENV': '"production"', __IIIUI_NS__: '"widget"' },
    plugins: [widgets, nativeUiPlugin()],
  })
  return outputFiles[0].text
}
