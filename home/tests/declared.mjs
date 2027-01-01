// Holds src/widgets.json against the widgets that the workers of this repository
// declare: each has a row, and each with settings has a sentence that names every
// one of them once and reads well with what they are set to by themselves. A
// widget without a row still works, with what its declaration says; this is so
// that nobody forgets.
//
// Reads what each native app's build leaves in dist/native.widgets.json:
//
//   pnpm --filter '@iii-workers/*-native-ui' exec node build.mjs
//   node home/tests/declared.mjs          the sentences too: --read
//
// With --warn it says what is missing and passes: a change of another worker does
// not wait for a row here.
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { isDeepStrictEqual } from 'node:util'
import { pieces, plain, read as readSay } from './say.mjs'

const ROOT = join(fileURLToPath(import.meta.url), '../../..')
const TABLE = 'home/src/widgets.json'
const read = (path) => JSON.parse(readFileSync(join(ROOT, path), 'utf8'))

/** The words of a text, as somebody would type them. */
const wordsOf = (text) => new Set(text.toLowerCase().match(/[a-z0-9]+/g) ?? [])

/** What is wrong with how a widget's sentence is written. */
function problemsOfSay(say, params) {
  const problems = []
  const parts = [] // { key, on, off, inBrackets }
  let open = false
  for (const piece of pieces(say)) {
    if (piece.odd) problems.push(`"${piece.odd}" is no setting`)
    if (piece.bracket) {
      if ((piece.bracket === '[') === open) problems.push(`"${piece.bracket}" out of place`)
      open = piece.bracket === '['
    }
    if (piece.key) parts.push({ ...piece, inBrackets: open })
  }
  if (open) problems.push('"[" is never closed')
  for (const param of params) {
    const named = parts.filter((part) => part.key === param.key)
    if (named.length !== 1) problems.push(`names "${param.key}" ${named.length} times, not once`)
    const sometimes = param.when !== undefined || param.sizes !== undefined
    for (const part of named) {
      if (part.inBrackets !== sometimes)
        problems.push(
          sometimes ? `"${param.key}" is not always there: [ … ]` : `"${param.key}" is always there, not in [ … ]`,
        )
      if (part.words !== undefined && !part.words.trim()) problems.push(`{${param.key}:|words} has no words`)
      if (param.kind === 'toggle' ? !part.on?.trim() || !part.off.trim() : part.on !== undefined)
        problems.push(`{${param.key}:with it|without it} is for a toggle, and a toggle has both`)
    }
  }
  for (const { key } of parts) {
    if (!params.some((param) => param.key === key)) problems.push(`"${key}" is no setting of it`)
  }
  if (!/^[A-Z].*[.]$/s.test(say)) problems.push('is no sentence')
  return problems
}

/** What a widget can't do without, by kind: its sentence asks for it. Any other setting is something by itself. */
const NEEDED = { 'state/breakdown': ['scope', 'field'], 'state/live': ['scope'] }

/** What the workers call the default of a list of theirs, which no declaration says. */
const DEFAULTS = {
  'cron::schedules::options': 'Any schedule',
  'github::repo::options': 'Any repository',
  'iii-cloud::environments::options': 'The one that needs a look',
  'queue::options': 'Where the wait is longest',
  'sentinel::groups::options': 'The one that needs you first',
  'system::disks': 'All disks',
  'system::gpus': 'Automatic',
  'system::interfaces': 'All interfaces',
}

/**
 * What a sentence says, each `{ how, parts }`: with what the settings are by themselves, before the workers' lists came
 * and after, at each size; with each part that a setting brings; with another value of each; and with nothing chosen.
 */
function readings(say, params, sizes) {
  const lists = params.filter((param) => param.fn && DEFAULTS[param.fn] !== undefined)
  const options = Object.fromEntries(
    lists.map(({ key, fn, default: value }) => [key, [{ value, label: DEFAULTS[fn] }]]),
  )
  const found = []
  const add = (how, given) => {
    const parts = readSay(say, params, given)
    if (!found.some((one) => plain(one.parts) === plain(parts))) found.push({ how, parts })
  }
  for (const size of sizes) add('by itself', { size })
  for (const size of sizes) add('with the lists', { size, options })
  // What a part asks of the settings it hangs on.
  const brought = ({ when = {} }) =>
    Object.fromEntries(
      Object.entries(when).map(([key, value]) => {
        const { kind, default: set } = params.find((param) => param.key === key)
        return [key, kind === 'many' ? [...new Set([...set, value])] : value]
      }),
    )
  for (const param of params) add('with its part', { values: brought(param) })
  for (const param of params) add('with the lists', { values: brought(param), options })
  for (const param of params) {
    const others = {
      toggle: () => [!param.default],
      number: () => [Number(param.default) + 1],
      text: () => ['blue whale'],
      from: () => ['acme-1'],
      one: () => param.options.map((option) => option.value),
      many: () => param.options.map((option) => [option.value]),
    }[param.kind]()
    for (const other of others) add('changed', { values: { ...brought(param), [param.key]: other }, options })
  }
  const nothing = params.map((param) => [param.key, { many: [], text: '', from: '' }[param.kind]])
  const chosen = Object.assign({}, ...params.map(brought))
  add('empty', { values: { ...Object.fromEntries(nothing.filter(([, value]) => value !== undefined)), ...chosen } })
  return found
}

/** What is wrong with what a sentence says while nobody chose anything. */
function problemsOfDefaults(kind, read) {
  const early = read.filter(({ how }) => how === 'by itself' || how === 'with its part')
  const asked = new Set(early.flatMap(({ parts }) => parts.filter((part) => part.unset).map((part) => part.key)))
  const problems = [...asked]
    .filter((key) => !NEEDED[kind]?.includes(key))
    .map((key) => `asks for "${key}", which is something by itself: {${key}:|words}, or NEEDED here`)
  for (const { how, parts } of read)
    if (how === 'with the lists') problems.push(`says something else once the lists came, {key:|words}: ${plain(parts)}`)
  return problems
}

/** What nobody would say. */
function problemsOfReading(text) {
  const problems = []
  if (/“”|""|\s[.,:]|[.,:]{2}|\s\s|[{}[\]]|undefined/.test(text)) problems.push('leaves a hole')
  if (/\b(\w+) (?:(?:an?|any|the) )?\1\b/i.test(text)) problems.push('says a word twice')
  if (/[a-z,] (?:Any|All|The|Where|Automatic|Every)\b/.test(text)) problems.push('has a capital in the middle: {key:}')
  return problems.map((problem) => `${problem}: ${text}`)
}

/** What is wrong with the table, each with the widget it is about. */
function problems(table, declared) {
  const found = []
  for (const [kind, widget] of declared) {
    const say = (problem) => found.push({ kind, problem })
    const row = table.declared[kind]
    if (!row) {
      const settings = widget.params.map((param) => `{${param.key}:}`).join(', ')
      const add = { asks: [], words: [], ...(settings && { say: `Show ${settings}.` }) }
      say(
        `no row. Add to "declared", with what it answers and the words to find it by: "${kind}": ${JSON.stringify(add)}`,
      )
      continue
    }
    const said = wordsOf(`${widget.title} ${widget.blurb}`)
    for (const word of row.words) if (said.has(word)) say(`"${word}" is in its title or blurb already`)
    for (const [, key] of (row.ideas ?? []).join(' ').matchAll(/\{(\w+)\}/g))
      if (!widget.params.some((param) => param.key === key)) say(`an idea names "${key}", which is no setting of it`)
    if (widget.params.length === 0) {
      if (row.say) say('a sentence, and no settings')
      continue
    }
    // Its own wins, as in the worker.
    const sentence = widget.say ?? row.say
    if (!sentence) {
      say(`no sentence ("say") for ${widget.params.map((param) => param.key).join(', ')}`)
      continue
    }
    const written = problemsOfSay(sentence, widget.params)
    if (written.length === 0) {
      const read = readings(sentence, widget.params, widget.sizes)
      written.push(...problemsOfDefaults(kind, read), ...read.flatMap(({ parts }) => problemsOfReading(plain(parts))))
    }
    for (const problem of written) say(problem)
  }
  for (const kind of Object.keys(table.declared))
    if (!declared.has(kind)) found.push({ kind, problem: 'no worker declares it any more' })
  return found
}

/** Every widget that is declared for Home, by kind: one that stands beside a conversation alone has no row. */
function declarations() {
  const declared = new Map()
  for (const worker of readdirSync(ROOT)) {
    // widgets/native-ui is no app: it is what the widgets that agents write import.
    if (!existsSync(join(ROOT, worker, 'native-ui/src/app.tsx'))) continue
    const dist = `${worker}/native-ui/dist`
    if (!existsSync(join(ROOT, dist, 'native.js'))) throw new Error(`${dist} is missing: build the native apps first`)
    // An app without widgets leaves no list.
    const built = `${dist}/native.widgets.json`
    if (!existsSync(join(ROOT, built))) continue
    for (const widget of read(built)) {
      if (widget.places && !widget.places.includes('dashboard')) continue
      declared.set(`${worker}/${widget.id}`, widget)
    }
  }
  return declared
}

for (const { name, parts, say, params, ...given } of read('home/tests/fixtures/say.json')) {
  const got = readSay(say, params, given)
  if (!isDeepStrictEqual(got, parts))
    throw new Error(`say.json, "${name}": reads "${plain(got)}", not "${plain(parts)}"`)
}
const table = read(TABLE)
const declared = declarations()
if (declared.size === 0) throw new Error('no widget is declared: is this the right folder?')
if (process.argv.includes('--read'))
  for (const [kind, { params, sizes, say = table.declared[kind]?.say }] of declared) {
    if (!say) continue
    console.log(kind)
    for (const { how, parts } of readings(say, params, sizes)) console.log(`  ${how}: ${plain(parts)}`)
  }
const found = problems(table, declared)
const warn = process.argv.includes('--warn')
for (const { kind, problem } of found) {
  // What GitHub shows beside the pull request has its own escapes.
  const escaped = `${kind}: ${problem}`.replaceAll('%', '%25').replaceAll('\n', '%0A')
  if (warn) console.log(`::warning file=${TABLE},title=Home does not know this widget well::${escaped}`)
  else console.error(`${kind}: ${problem}`)
}
if (found.length) console.error(`\nThe table is ${TABLE}; tech-specs/2026-12-home-views says how to write a row.`)
else console.log(`${declared.size} widgets, each with its row`)
if (found.length && !warn) process.exit(1)
