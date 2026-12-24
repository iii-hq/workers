import { resolve } from 'node:path'
import { eachRunning, hiddenReads, some } from './hidden-reads.mjs'

const src = resolve(import.meta.dirname, '../src')
const NOT_THE_CONSOLE = /[\\/]src[\\/](demo|stress)[\\/]/
const reads = hiddenReads(src)

const LIVE =
  "`<LiveText read={() => …} />` or `useLive(() => …)` from '@/hooks/use-live-text'"
const HELP = {
  'the clock': LIVE,
  'the date format setting': LIVE,
  'the address': "`useHash()` from '@/hooks/use-hash-route'",
}

const calledName = (call) => call.callee.property?.name ?? call.callee.name

/** What a component or hook is called, `null` for a function that is neither. */
function drawnName(fn) {
  if (fn.async || fn.generator || !fn.body) return null
  let node = fn
  while (
    node.parent.type === 'CallExpression' &&
    /^(memo|forwardRef)$/.test(calledName(node.parent))
  )
    node = node.parent
  const name = fn.id?.name ?? node.parent.id?.name
  if (name ? !/^(use)?[A-Z]/.test(name) : node === fn) return null
  // As the compiler tells them: they draw something or use a hook.
  const draws = some(
    fn.body,
    (part) =>
      part.type.startsWith('JSX') ||
      (part.type === 'CallExpression' &&
        /^use([A-Z]|$)/.test(calledName(part) ?? '')),
  )
  return draws ? (name ?? 'This component') : null
}

const optsOut = (body) =>
  Array.isArray(body) &&
  body.some((node) => /^use no (memo|forget)$/.test(node.directive))

/**
 * The React Compiler keeps what a component drew until something it was given
 * changes. What it read by itself is not among that, so the text stands still.
 */
export default {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      hidden:
        '`{{name}}` reads {{what}} while drawing. React is not told when that changes, and the React Compiler keeps the old text. Use {{help}}. See ade/web/AGENTS.md, React Compiler.',
    },
  },
  create(context) {
    const { ast, scopeManager } = context.sourceCode
    if (optsOut(ast.body) || NOT_THE_CONSOLE.test(context.filename)) return {}
    let entered = false
    const check = (fn) => {
      const name = drawnName(fn)
      if (!name || optsOut(fn.body.body)) return
      if (!entered) reads.enter(context.filename, ast, scopeManager)
      entered = true
      const look = (node) => {
        const what = reads.read(node)
        if (!what) return
        const help = HELP[what] ?? 'state, or `useSyncExternalStore`'
        context.report({
          node,
          messageId: 'hidden',
          data: { name, what, help },
        })
      }
      // `{ now = Date.now() }`: kept as long as nobody gives a `now`.
      for (const param of fn.params)
        eachRunning({ body: param }, (node) => {
          if (node.type === 'AssignmentPattern')
            eachRunning({ body: node.right }, look)
        })
      eachRunning(fn, look)
    }
    return {
      FunctionDeclaration: check,
      FunctionExpression: check,
      ArrowFunctionExpression: check,
    }
  },
}
