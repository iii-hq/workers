// Every TSX file of the repository's native screens, through Babel's Solid
// preset, which builds them, and through the worker's compiler: printed the
// same way, the two are equal.
import { globSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { babel, build, compile, finish, repository } from './kit.mjs'

const RENDERER = '@iii-dev/native-ui/renderer'
const { transformSync } = build('@babel/core')
const presets = [
  [build('babel-preset-solid'), { generate: 'universal', moduleName: RENDERER }],
  [build('@babel/preset-typescript'), { isTSX: true, allExtensions: true }],
]
const { parse } = babel('@babel/parser')
const generate = babel('@babel/generator').default
const esbuild = build('esbuild')

/** The helpers' import apart, which each writes its own way, and their names of a ref. */
function printed(code) {
  const helpers = []
  const rest = code.replace(/import \{([^}]*)\} from ["']@iii-dev\/native-ui\/renderer["'];/g, (_, names) => {
    helpers.push(...names.split(',').map((name) => name.trim()))
    return ''
  })
  const options = { loader: 'js', minifySyntax: true, minifyWhitespace: true, target: 'esnext', legalComments: 'none' }
  const small = esbuild.transformSync(rest, options).code
  const js = generate(parse(small, { sourceType: 'module' }), { comments: false }).code
  const used = helpers.filter((helper) => js.includes(`${helper.split(' as ')[1]}(`))
  return `// ${used.sort().join(', ')}\n${js.replace(/\b_(ref|self|c)\$\d*/g, '_$1$')}`
}

const screens = globSync(join(repository, '*/native-ui/src/**/*.tsx'))
const corners = globSync(join(repository, 'crates/widget-compiler/tests/corners/*.tsx'))
const wrong = []
for (const file of [...screens, ...corners]) {
  const source = readFileSync(file, 'utf8')
  const name = file.slice(repository.length)
  try {
    const theirs = printed(transformSync(source, { filename: file, babelrc: false, configFile: false, presets }).code)
    const ours = printed(compile(source, { modules: true }).code)
    if (theirs === ours) continue
    const lines = ours.split('\n')
    const at = theirs.split('\n').findIndex((line, index) => line !== lines[index])
    wrong.push(`${name}\n  Babel: ${theirs.split('\n')[at]?.trim()}\n  ours:  ${lines[at]?.trim()}`)
  } catch (error) {
    wrong.push(`${name}: ${error.message}`)
  }
}
if (screens.length < 100) wrong.push(`only ${screens.length} screens found`)
finish(wrong, `${screens.length} screens and ${corners.length} corners, ${wrong.length} not the same`)
