// Holds src/widgets.json against the widgets that the workers of this repository
// declare: each has a row, and each with settings has a sentence that names every
// one of them once. A widget without a row still works, with what its declaration
// says; this is so that nobody forgets.
//
// Reads what each native app's build leaves in dist/native.widgets.json:
//
//   pnpm --filter '@iii-workers/*-native-ui' exec node build.mjs
//   node home/tests/declared.mjs
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = join(fileURLToPath(import.meta.url), '../../..')
const read = (path) => JSON.parse(readFileSync(join(ROOT, path), 'utf8'))

/** The words of a text, as somebody would type them. */
const wordsOf = (text) => new Set(text.toLowerCase().match(/[a-z0-9]+/g) ?? [])

/** What is wrong with a widget's sentence. */
export function problemsOfSay(say, params) {
  const problems = []
  const parts = [] // { key, words, inside }
  let inside = false
  for (const piece of say.match(/\{[^{}]*\}|[[\]]|[^{}[\]]+|./gs) ?? []) {
    if (piece === '[' || piece === ']') {
      if ((piece === '[') === inside) problems.push(`"${piece}" out of place`)
      inside = piece === '['
      parts.push({ bracket: piece })
      continue
    }
    const slot = piece.match(/^\{([a-z][A-Za-z0-9_-]*)(?::([^|]*)(?:\|(.*))?)?\}$/s)
    if (slot) parts.push({ key: slot[1], on: slot[2], off: slot[3], inside })
    else if (/[{}]/.test(piece)) problems.push(`"${piece}" is no setting`)
  }
  if (inside) problems.push('"[" is never closed')
  for (const param of params) {
    const named = parts.filter((part) => part.key === param.key)
    if (named.length !== 1) problems.push(`names "${param.key}" ${named.length} times, not once`)
    const sometimes = param.when !== undefined || param.sizes !== undefined
    for (const part of named) {
      if (part.inside !== sometimes)
        problems.push(sometimes ? `"${param.key}" is not always there: [ … ]` : `"${param.key}" is always there, not in [ … ]`)
      const toggle = Boolean(part.on) || part.off !== undefined
      if (toggle !== (param.kind === 'toggle')) problems.push(`{${param.key}:with it|without it} is for a toggle`)
    }
  }
  for (const { key } of parts) {
    if (key && !params.some((param) => param.key === key)) problems.push(`"${key}" is no setting of it`)
  }
  if (!/^[A-Z].*[.]$/s.test(say)) problems.push('is no sentence')
  return problems
}

export function problems(table, declared) {
  const found = []
  for (const [kind, widget] of declared) {
    const row = table.declared[kind]
    if (!row) {
      found.push(`${kind}: no row. Add its "asks", "words"${widget.params.length ? ' and "say"' : ''}`)
      continue
    }
    const said = wordsOf(`${widget.title} ${widget.blurb}`)
    for (const word of row.words) if (said.has(word)) found.push(`${kind}: "${word}" is in its title or blurb already`)
    if (widget.params.length === 0 && row.say) found.push(`${kind}: a sentence, and no settings`)
    if (widget.params.length > 0) {
      if (!row.say) found.push(`${kind}: no sentence ("say") for ${widget.params.map((param) => param.key).join(', ')}`)
      else for (const problem of problemsOfSay(row.say, widget.params)) found.push(`${kind}: ${problem}`)
    }
  }
  for (const kind of Object.keys(table.declared)) if (!declared.has(kind)) found.push(`${kind}: no worker declares it any more`)
  return found
}

/** Every widget that is declared, by kind. */
function declarations() {
  const declared = new Map()
  for (const worker of readdirSync(ROOT)) {
    if (!existsSync(join(ROOT, worker, 'native-ui/build.mjs'))) continue
    const dist = `${worker}/native-ui/dist`
    if (!existsSync(join(ROOT, dist, 'native.js'))) throw new Error(`${dist} is missing: build the native apps first`)
    // An app without widgets leaves no list.
    const built = `${dist}/native.widgets.json`
    if (!existsSync(join(ROOT, built))) continue
    for (const widget of read(built)) declared.set(`${worker}/${widget.id}`, widget)
  }
  return declared
}

const declared = declarations()
const found = problems(read('home/src/widgets.json'), declared)
if (declared.size === 0) found.push('no widget is declared: is this the right folder?')
for (const problem of found) console.error(problem)
if (found.length) {
  console.error('\nThe table is home/src/widgets.json; tech-specs/2026-12-home-views says how to write a row.')
  process.exit(1)
}
console.log(`${declared.size} widgets, each with its row`)
