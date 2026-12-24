/**
 * What `shareStrings` does to a finished bundle (build.mjs): a string that is
 * written many times (`"center"`) is written once, as a variable of the
 * function the bundle is, and read by a short name everywhere else.
 *
 * Which strings, and where they are, comes from the syntax tree. What isn't
 * a value stays as it is: a key of an object or a class, a directive, what
 * an import or an export names, the text of a template, a regular
 * expression. The build then has `checkShared` read the result again and
 * compare it with the bundle, node by node, with each string back at its
 * place: it fails where they differ. That is of what is written, so what a
 * program reads of its own names or text it can't see: a direct `eval` and
 * `with` fail the build here, and a function's own text (`f.toString()`) is
 * another one, which nothing can find.
 */

import { parseSync, types as t } from '@babel/core'

/**
 * How many bytes one has to save, in all its places, to be shared. The app's
 * engine looks for a variable among all of the bundle's, one by one, each
 * time a name is read, as it compiles: with every string that is shorter so
 * a bundle of 640 KiB lost 25 KiB and compiled 8 % slower, and with these
 * 15 KiB and 2.5 %. Evaluating and drawing take as long as before.
 */
const WORTH = 100

const parse = (source) => parseSync(source, { sourceType: 'script', babelrc: false, configFile: false, ast: true })
const bytesOf = (s) => Buffer.byteLength(s, 'utf8')
const isPart = (c) => c !== undefined && /[\p{ID_Continue}$\u200c\u200d]/u.test(c)

/** The short names, the shortest first. */
function* namesOf(taken) {
  const first = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_$'
  const rest = `${first}0123456789`
  let before = ['']
  for (;;) {
    const now = []
    for (const b of before) {
      for (const c of b ? rest : first) {
        now.push(b + c)
        if (!taken.has(b + c) && t.isValidIdentifier(b + c)) yield b + c
      }
    }
    before = now
  }
}

/** Whether a string at `key` of `parent` is a value, and not the name of something. */
function isValue(parent, key) {
  if (key === 'key') return false
  // `delete "x"` is true, and of a variable false.
  if (t.isUnaryExpression(parent, { operator: 'delete' })) return false
  if (t.isImportOrExportDeclaration(parent) || t.isModuleSpecifier(parent) || t.isImportAttribute(parent)) return false
  return !(
    t.isImport(parent.callee) ||
    t.isImportExpression(parent) ||
    t.isIdentifier(parent.callee, { name: 'require' })
  )
}

/** The body of the one function a bundle is: `(() => { … })()`. */
function bodyOf(file) {
  const [only, more] = file.program.body
  const made =
    !more && t.isExpressionStatement(only) && t.isCallExpression(only.expression) ? only.expression.callee : null
  if (!t.isFunction(made) || !t.isBlockStatement(made.body))
    throw new Error('shareStrings: the bundle is not one function')
  return made.body
}

/** Every string that is a value, by what it says, and every name the bundle has. */
function read(file) {
  const strings = new Map()
  const names = new Set()
  t.traverseFast(file, (node) => {
    if (t.isWithStatement(node) || (t.isCallExpression(node) && t.isIdentifier(node.callee, { name: 'eval' })))
      throw new Error(
        `shareStrings: the bundle has a direct eval or a with (at ${node.start}), which can find the new names. Build it without shareStrings`,
      )
    if (t.isIdentifier(node)) names.add(node.name)
    for (const key of t.VISITOR_KEYS[node.type] ?? []) {
      for (const child of [node[key]].flat()) {
        if (!t.isStringLiteral(child) || !isValue(node, key)) continue
        if (!strings.has(child.value)) strings.set(child.value, [])
        strings.get(child.value).push(child)
      }
    }
  })
  return { strings, names }
}

/** `{ source, names }`: the bundle with its strings shared, and what each new name says; the same bundle where none is worth it. */
export function shareStrings(bundle, worth = WORTH) {
  const file = parse(bundle)
  const { strings, names: taken } = read(file)
  const names = new Map()
  const edits = []
  const made = []
  const free = namesOf(taken)
  let name = free.next().value
  // The ones that are there most often have the shortest names.
  for (const [value, places] of [...strings].sort((a, b) => b[1].length - a[1].length)) {
    const [text] = places.map((n) => bundle.slice(n.start, n.end)).sort((a, b) => bytesOf(a) - bytesOf(b))
    // `return"x"` and `"x"in y` need a space beside a name.
    const written = places.map((n) => ({
      from: n.start,
      to: n.end,
      text: `${isPart(bundle[n.start - 1]) ? ' ' : ''}${name}${isPart(bundle[n.end]) ? ' ' : ''}`,
    }))
    const before = places.reduce((sum, n) => sum + bytesOf(bundle.slice(n.start, n.end)), 0)
    const after = written.reduce((sum, w) => sum + bytesOf(w.text), bytesOf(`${name}=${text},`))
    if (before - after < Math.max(worth, 1)) continue
    names.set(name, value)
    made.push(`${name}=${text}`)
    edits.push(...written)
    name = free.next().value
  }
  if (!made.length) return { source: bundle, names }
  const body = bodyOf(file)
  const start = body.directives.at(-1)?.end ?? body.start + 1
  edits.push({ from: start, to: start, text: `var ${made.join(',')};` })
  const parts = []
  let at = 0
  for (const { from, to, text } of edits.sort((a, b) => a.from - b.from || a.to - b.to)) {
    parts.push(bundle.slice(at, from), text)
    at = to
  }
  const source = parts.join('') + bundle.slice(at)
  return bytesOf(source) < bytesOf(bundle) ? { source, names } : { source: bundle, names: new Map() }
}

/** Where a node was written, and how: not what it says. */
const PLACE = new Set(['start', 'end', 'loc', 'range', 'extra', 'errors', 'tokens', 'comments'])
const COMMENTS = /^(leading|inner|trailing)Comments$/

/** Throws unless `source` is `bundle`, node by node, with what each of `names` says back at its places. */
export function checkShared(bundle, source, names) {
  const differs = (at) => {
    throw new Error(`shareStrings: the bundle is not the same program with its strings back (at ${at?.start ?? 0})`)
  }
  let shared
  try {
    shared = parse(source)
  } catch (err) {
    throw new Error(`shareStrings: the bundle doesn't parse with its strings shared: ${err.message}`)
  }
  if (!names.size && source === bundle) return
  const [made] = bodyOf(shared).body.splice(0, 1)
  const said = t.isVariableDeclaration(made, { kind: 'var' }) ? made.declarations : []
  if (said.length !== names.size) differs(made)
  for (const { id, init } of said) if (!t.isStringLiteral(init) || names.get(id.name) !== init.value) differs(id)
  const same = (was, is, holder, key) => {
    if (t.isIdentifier(is) && names.has(is.name)) {
      if (!t.isStringLiteral(was) || !isValue(holder, key) || was.value !== names.get(is.name)) differs(is)
      return
    }
    if (Array.isArray(was)) {
      if (!Array.isArray(is) || is.length !== was.length) differs(holder)
      for (const [i, w] of was.entries()) same(w, is[i], holder, key)
      return
    }
    if (!was || !is || typeof was !== 'object' || typeof is !== 'object') {
      if (!Object.is(was, is)) differs(holder)
      return
    }
    for (const k of new Set([...Object.keys(was), ...Object.keys(is)]))
      if (!PLACE.has(k) && !COMMENTS.test(k)) same(was[k], is[k], is, k)
  }
  same(parse(bundle).program, shared.program, shared.program, 'program')
}
