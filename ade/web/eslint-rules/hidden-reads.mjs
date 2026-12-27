/**
 * Which calls read something that changes without React being told: the clock,
 * the address, browser storage, the date format setting or a module variable.
 * `shortAge(at)` looks harmless and has the clock inside, so calls are followed
 * into the files of `src/`.
 */
import { existsSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { parseForESLint } from '@typescript-eslint/parser'

/** Of packages, which are not followed. `index` is the argument that replaces the read. */
const PACKAGES = {
  // `useLocale` and `useMessages` follow the language; these don't.
  'gt-react': {
    getLocale: { always: 'the language', defaults: [] },
    getMessages: { always: 'the language', defaults: [] },
  },
  '@iii-dev/console-ui/format': {
    formatRelative: { defaults: [{ index: 1, what: 'the clock' }] },
    formatDateTime: {
      defaults: [{ index: 2, what: 'the date format setting' }],
    },
    getDateTimeFormat: { always: 'the date format setting', defaults: [] },
  },
}

const FUNCTIONS = new Set([
  'FunctionDeclaration',
  'FunctionExpression',
  'ArrowFunctionExpression',
])
export const isFunction = (node) => FUNCTIONS.has(node?.type)

function childrenOf(node) {
  const out = []
  for (const [key, value] of Object.entries(node)) {
    if (key === 'parent' || key === 'loc' || key === 'range') continue
    for (const child of Array.isArray(value) ? value : [value])
      if (typeof child?.type === 'string') out.push(child)
  }
  return out
}

function setParents(node) {
  for (const child of childrenOf(node)) {
    child.parent = node
    setParents(child)
  }
}

export function some(node, test) {
  return test(node) || childrenOf(node).some((child) => some(child, test))
}

const nameOf = (node) => node?.name ?? node?.value
const calledName = (call) => nameOf(call.callee?.property ?? call.callee)
/** `new URL(link, location.href)`: only what a link is relative to. */
const isUrlBase = (node) =>
  node.parent?.type === 'NewExpression' &&
  node.parent.callee.name === 'URL' &&
  node.parent.arguments[1] === node
const isWritten = (node) =>
  node.parent?.type === 'AssignmentExpression' && node.parent.left === node

/** Calls whose function runs right away, as part of what is around it: which
 * argument that is, and how many arguments it is given in turn. */
const RUNS_NOW = new Map([
  ...'map filter flatMap forEach some every find findIndex findLast'
    .split(' ')
    .map((name) => [name, { at: 0, given: 3 }]),
  ['reduce', { at: 0, given: 4 }],
  ['sort', { at: 0, given: 2 }],
  ['toSorted', { at: 0, given: 2 }],
  ['from', { at: 1, given: 2 }],
  ['useMemo', { at: 0, given: 0 }],
])
/** `Children.map(children, fn)` has its function second. */
const callbackOf = (call) =>
  /^Children$/.test(nameOf(call.callee.object?.property ?? call.callee.object))
    ? { at: 1, given: 2 }
    : RUNS_NOW.get(calledName(call))
const runsNow = (fn) =>
  fn.parent?.type === 'CallExpression' &&
  (fn.parent.callee === fn ||
    fn.parent.arguments[callbackOf(fn.parent)?.at] === fn)

/** `if (ref.current === null) ref.current = …`: a start value, read once. */
function isRefStart(node) {
  if (node.type !== 'AssignmentExpression') return false
  if (nameOf(node.left.property) !== 'current') return false
  if (node.operator === '??=' || node.operator === '||=') return true
  const block = node.parent.parent
  const test = (block?.type === 'BlockStatement' ? block.parent : block)?.test
  // `null` for `default:` and `for (;;)`.
  return !!test && some(test, (part) => nameOf(part.property) === 'current')
}

/** `useRef(…)`, `useState(…)` and `useMemo(…, [])`: made once. */
function isStart(node) {
  if (node.type !== 'CallExpression') return false
  const name = calledName(node)
  return (
    /^use(Ref|State|Reducer)$/.test(name) ||
    (name === 'useMemo' && node.arguments[1]?.elements?.length === 0)
  )
}

/** Visit what runs each time `fn` is called; start values run once. */
export function eachRunning(fn, visit) {
  const walk = (node) => {
    if (isFunction(node) && !runsNow(node)) return
    if (isRefStart(node)) return
    if (isStart(node)) return
    visit(node)
    childrenOf(node).forEach(walk)
  }
  walk(fn.body)
}

/** Some value an operation hands to its function. */
const GIVEN = { type: 'Given' }

/** A file: its scopes say what each name stands for. */
export class Module {
  constructor(path, ast, scopeManager) {
    this.path = path
    this.references = new Map()
    for (const scope of scopeManager.scopes)
      for (const reference of scope.references)
        this.references.set(reference.identifier, reference)
    this.top =
      scopeManager.scopes.find((scope) => scope.type === 'module') ??
      scopeManager.scopes[0]
    this.changing = new Set(
      this.top.variables.filter((variable) => changes(variable)),
    )
    this.exports = new Map()
    this.stars = []
    for (const node of ast.body) this.#export(node)
  }

  #export(node) {
    if (node.type === 'ExportAllDeclaration' && !node.exported)
      this.stars.push(node.source.value)
    if (node.type === 'ExportDefaultDeclaration') {
      const { declaration } = node
      this.exports.set(
        'default',
        isFunction(declaration)
          ? { fn: declaration }
          : { local: declaration.name },
      )
    }
    if (node.type !== 'ExportNamedDeclaration') return
    for (const spec of node.specifiers)
      this.exports.set(
        nameOf(spec.exported),
        node.source
          ? { from: node.source.value, name: nameOf(spec.local) }
          : { local: nameOf(spec.local) },
      )
    const { declaration } = node
    if (declaration?.id)
      this.exports.set(declaration.id.name, { local: declaration.id.name })
    for (const { id } of declaration?.declarations ?? [])
      if (id.name) this.exports.set(id.name, { local: id.name })
  }

  variable(identifier) {
    return this.references.get(identifier)?.resolved ?? null
  }

  isGlobal(node, name) {
    if (node?.type === 'Identifier') {
      const reference = this.references.get(node)
      return (
        node.name === name && !!reference && !reference.resolved?.defs.length
      )
    }
    return (
      node?.type === 'MemberExpression' &&
      !node.computed &&
      node.property.name === name &&
      ['window', 'document', 'globalThis'].some((host) =>
        this.isGlobal(node.object, host),
      )
    )
  }

  /** What `node` itself reads, without the functions it calls. */
  read(node) {
    if (node.type === 'NewExpression' || node.type === 'CallExpression') {
      const { callee, arguments: args } = node
      const { object, property } = callee
      if (this.isGlobal(callee, 'Date'))
        return args.length === 0 || node.type === 'CallExpression'
          ? 'the clock'
          : null
      if (nameOf(property) === 'now')
        if (
          this.isGlobal(object, 'Date') ||
          this.isGlobal(object, 'performance')
        )
          return 'the clock'
      if (nameOf(property) === 'getItem' && this.#isStorage(object))
        return 'browser storage'
    }
    if (node.type === 'MemberExpression' && !isWritten(node)) {
      if (node.computed && this.#isStorage(node.object))
        return 'browser storage'
      if (
        this.isGlobal(node.object, 'location') &&
        /^(hash|href)$/.test(nameOf(node.property)) &&
        !isUrlBase(node)
      )
        return 'the address'
    }
    if (
      node.type === 'VariableDeclarator' &&
      node.id.type === 'ObjectPattern' &&
      this.isGlobal(node.init, 'location') &&
      node.id.properties.some(({ key }) => /^(hash|href)$/.test(nameOf(key)))
    )
      return 'the address'
    if (node.type === 'Identifier') {
      const reference = this.references.get(node)
      if (
        reference?.isRead() &&
        !reference.isWrite() &&
        reference.isValueReference !== false &&
        node.parent.type !== 'TSTypeQuery' &&
        this.changing.has(reference.resolved)
      )
        return `the module variable \`${node.name}\``
    }
    return null
  }

  #isStorage(node) {
    return (
      this.isGlobal(node, 'localStorage') ||
      this.isGlobal(node, 'sessionStorage')
    )
  }
}

function functionAround(node) {
  let at = node.parent
  while (at && !isFunction(at)) at = at.parent
  return at ?? null
}

/** A module `let` that a function sets again, for more than its first value. */
function changes(variable) {
  const [def] = variable.defs
  if (def?.type !== 'Variable' || def.parent.kind === 'const') return false
  return variable.references.some((reference) => {
    if (!reference.isWrite() || reference.init) return false
    const fn = functionAround(reference.identifier)
    if (!fn) return false
    const name = fn.id?.name ?? fn.parent?.id?.name ?? ''
    if (/ForTests?$/.test(name)) return false
    return !isFirstValue(variable, reference.identifier, fn)
  })
}

const isNothing = (node) =>
  node.type === 'Literal'
    ? node.value === null
    : node.type === 'Identifier' && node.name === 'undefined'

/** `x ??= …`, `if (!x) x = …` and `if (x) return x; x = …`, and no other test:
 * `if (x === next) return` is a store that is set again and again. */
function isFirstValue(variable, identifier, fn) {
  if (/^(\?\?|\|\|)=$/.test(identifier.parent.operator)) return true
  const own = new Set(variable.references.map((r) => r.identifier))
  const compares = (test, operator) =>
    test.type === 'BinaryExpression' &&
    operator.test(test.operator) &&
    ((own.has(test.left) && isNothing(test.right)) ||
      (own.has(test.right) && isNothing(test.left)))
  const isEmpty = (test) =>
    (test.type === 'UnaryExpression' &&
      test.operator === '!' &&
      own.has(test.argument)) ||
    compares(test, /^===?$/)
  const isThere = (test) => own.has(test) || compares(test, /^!==?$/)
  for (let at = identifier; at !== fn; at = at.parent) {
    if (at.parent.type === 'IfStatement' && at.parent.consequent === at)
      if (isEmpty(at.parent.test)) return true
    if (at.parent.type === 'BlockStatement')
      for (const before of at.parent.body.slice(0, at.parent.body.indexOf(at)))
        if (before.type === 'IfStatement' && isThere(before.test))
          if (some(before.consequent, (n) => n.type === 'ReturnStatement'))
            return true
  }
  return false
}

/** Whether a call hands over what would be read otherwise. */
function isGiven(args, { index, property }) {
  const at = args.findIndex((arg) => arg.type === 'SpreadElement')
  if (at !== -1 && at <= index) return true
  const arg = args[index]
  if (!arg || (arg.type === 'Identifier' && arg.name === 'undefined'))
    return false
  if (!property || arg.type !== 'ObjectExpression') return true
  return arg.properties.some(
    (prop) => prop.type === 'SpreadElement' || nameOf(prop.key) === property,
  )
}

const ENDINGS = ['', '.ts', '.tsx', '/index.ts', '/index.tsx']

/** Follows calls through the files under `src`. */
export function hiddenReads(src) {
  const files = new Map()
  const own = new WeakMap()
  let targets = new Map()
  let turn = 0
  let linted = null

  /** `null` for a file that is gone or doesn't parse: it says so itself. */
  const load = (path) => {
    if (path === linted?.path) return linted
    const known = files.get(path)
    if (known?.turn === turn) return known.module
    const changed = statSync(path, { throwIfNoEntry: false })?.mtimeMs
    if (known && known.changed === changed) {
      known.turn = turn
      return known.module
    }
    let module = null
    try {
      const { ast, scopeManager } = parseForESLint(readFileSync(path, 'utf8'), {
        ecmaFeatures: { jsx: path.endsWith('x') },
        sourceType: 'module',
        range: true,
      })
      setParents(ast)
      module = new Module(path, ast, scopeManager)
    } catch {}
    files.set(path, { module, changed, turn })
    return module
  }

  const locate = (from, importer) => {
    const base = from.startsWith('@/')
      ? join(src, from.slice(2))
      : from.startsWith('.')
        ? resolve(dirname(importer), from)
        : null
    if (!base?.startsWith(src)) return null
    return (
      ENDINGS.map((ending) => base + ending).find(
        (path) =>
          /\.tsx?$/.test(path) && existsSync(path) && statSync(path).isFile(),
      ) ?? null
    )
  }

  const imported = (from, name, importer, seen) => {
    if (Object.hasOwn(PACKAGES[from] ?? {}, name))
      return { known: PACKAGES[from][name] }
    const path = locate(from, importer)
    const key = `${path}\0${name}`
    if (!path || seen.has(key)) return null
    seen.add(key)
    const module = load(path)
    const entry = module?.exports.get(name)
    if (entry?.fn) return { module, fn: entry.fn }
    if (entry?.from) return imported(entry.from, entry.name, path, seen)
    if (entry) return ofVariable(module, module.top.set.get(entry.local), seen)
    for (const star of module?.stars ?? []) {
      const found = imported(star, name, path, seen)
      if (found) return found
    }
    return null
  }

  /** The function a name stands for, `{ module, fn }` or a package's. */
  const ofVariable = (module, variable, seen = new Set(), member) => {
    const def = variable?.defs.at(-1)
    if (def?.type === 'ImportBinding') {
      const { node, parent } = def
      const name =
        node.type === 'ImportNamespaceSpecifier'
          ? member
          : node.type === 'ImportDefaultSpecifier'
            ? 'default'
            : nameOf(node.imported)
      return name
        ? imported(parent.source.value, name, module.path, seen)
        : null
    }
    if (def?.type === 'FunctionName') return { module, fn: def.node }
    if (def?.type !== 'Variable' || def.node.id.type !== 'Identifier')
      return null
    const { init } = def.node
    const fn =
      init?.type === 'CallExpression' && calledName(init) === 'useCallback'
        ? init.arguments[0]
        : init
    return isFunction(fn) ? { module, fn } : null
  }

  const targetOf = (module, name) => {
    if (targets.has(name)) return targets.get(name)
    const isMember = name.type === 'MemberExpression'
    const found = ofVariable(
      module,
      module.variable(isMember ? name.object : name),
      new Set(),
      isMember && !name.computed ? name.property.name : undefined,
    )
    // Something that has members, but isn't a namespace, is no function here.
    const target =
      isMember && found?.fn && !namespace(module, name) ? null : found
    targets.set(name, target)
    return target
  }
  const namespace = (module, { object }) =>
    module.variable(object)?.defs[0]?.node.type === 'ImportNamespaceSpecifier'

  /** The functions a node calls: `f(…)`, and `list.map(f)`. */
  const callsOf = (node) => {
    if (node.type !== 'CallExpression') return []
    const calls = [{ name: node.callee, args: node.arguments }]
    const runs = callbackOf(node)
    const callback = node.arguments[runs?.at]
    if (callback?.type === 'Identifier')
      calls.push({ name: callback, args: Array(runs.given).fill(GIVEN) })
    return calls.filter(({ name }) =>
      /^(Identifier|MemberExpression)$/.test(name.type),
    )
  }

  /** What a function reads itself, what for want of an argument, and its calls. */
  const describe = ({ module, fn }) => {
    if (own.has(fn)) return own.get(fn)
    const about = { always: null, defaults: [], calls: [] }
    own.set(fn, about)
    if (!fn.body) return about
    // All of `Date.now() / 1000`, and what `now = clock()` calls.
    const addDefault = (pattern, place) => {
      if (pattern?.type !== 'AssignmentPattern') return
      eachRunning({ body: pattern.right }, (node) => {
        const what = module.read(node)
        if (what) about.defaults.push({ ...place, what })
        for (const call of callsOf(node))
          about.defaults.push({ ...place, call })
      })
    }
    fn.params.forEach((param, index) => {
      addDefault(param, { index })
      const pattern = param.type === 'AssignmentPattern' ? param.left : param
      for (const { key, value } of pattern.properties ?? [])
        addDefault(value, { index, property: nameOf(key) })
    })
    eachRunning(fn, (node) => {
      about.always ??= module.read(node)
      about.calls.push(...callsOf(node))
    })
    return about
  }

  const follow = (module, { name, args }, seen) => {
    const target = targetOf(module, name)
    if (!target) return null
    // Hooks tell their component themselves, components are looked at alone.
    if (/^(use)?[A-Z]/.test(nameOf(name.property ?? name))) return null
    // What it returns is a promise, not a text.
    if (target.fn?.async || target.fn?.generator) return null
    const about = target.known ?? describe(target)
    for (const read of about.defaults) {
      if (isGiven(args, read)) continue
      if (read.what) return read.what
      if (seen.has(read)) continue
      seen.add(read)
      const what = follow(target.module, read.call, seen)
      if (what) return what
    }
    if (about.always) return about.always
    if (target.known || seen.has(target.fn)) return null
    seen.add(target.fn)
    for (const call of about.calls) {
      const what = follow(target.module, call, seen)
      if (what) return what
    }
    return null
  }

  return {
    /** The linted file as the linter has it: an editor's isn't saved yet. */
    enter(path, ast, scopeManager) {
      turn++
      targets = new Map()
      linted = new Module(path, ast, scopeManager)
      return linted
    },
    /** What a node of the linted file reads, itself or by what it calls. */
    read(node) {
      const what = linted.read(node)
      if (what) return what
      for (const call of callsOf(node)) {
        const read = follow(linted, call, new Set())
        if (read) return read
      }
      return null
    },
  }
}
