/* The console's own rules (`eslint.rules.config.mjs`). One that has to be
 * broken takes `// eslint-disable-next-line console/<rule> -- <why>`. */

import noUntranslatedCopy from './no-untranslated-copy.mjs'

/* On these a `title` names what is embedded; it is not a tooltip. */
const EMBEDS = new Set(['embed', 'iframe', 'object'])

/** The browser's own tooltip: late, unstyled, and never there on a phone. */
const noNativeTooltip = {
  meta: { type: 'problem', schema: [] },
  create: (context) => ({
    JSXOpeningElement({ name, attributes }) {
      if (name.type !== 'JSXIdentifier' || !/^[a-z]/.test(name.name)) return
      if (EMBEDS.has(name.name)) return
      const title = attributes.find(
        (attribute) =>
          attribute.type === 'JSXAttribute' && attribute.name.name === 'title',
      )
      if (!title) return
      context.report({
        node: title,
        message:
          "`title` is the browser's own tooltip. Use Tooltip from components/shadcn/tooltip.",
      })
    },
  }),
}

/**
 * A lint or type rule that is switched off says why. A bare `eslint-disable`
 * for everything switches this one off as well, so it goes unseen.
 */
const suppressionReason = {
  meta: { type: 'suggestion', schema: [] },
  create: (context) => ({
    Program() {
      const { sourceCode } = context
      const report = ({ loc }, how) =>
        context.report({
          loc,
          message: `Say why this is switched off: ${how}.`,
        })
      for (const directive of sourceCode.getDisableDirectives().directives) {
        if (directive.type === 'enable' || directive.justification) continue
        report(directive.node, 'end the line with `-- <why>`')
      }
      for (const comment of sourceCode.getAllComments()) {
        const off = /^[\s*]*@ts-(?:expect-error|ignore|nocheck)\b(.*)/s.exec(
          comment.value,
        )
        if (off && !/\w/.test(off[1])) report(comment, 'write it behind')
      }
    },
  }),
}

const calledName = ({ callee }) =>
  callee.type === 'MemberExpression' ? callee.property.name : callee.name

/** Whether `callee` names what `useState` or `useReducer` gave to set state. */
function isSetter(sourceCode, callee) {
  const { references } = sourceCode.getScope(callee)
  const variable = references.find(
    ({ identifier }) => identifier === callee,
  )?.resolved
  const { id, init } = variable?.defs[0]?.node ?? {}
  return (
    id?.type === 'ArrayPattern' &&
    id.elements[1]?.name === variable.name &&
    init?.type === 'CallExpression' &&
    /^use(State|Reducer)$/.test(calledName(init))
  )
}

/* What the browser and the clock say is there only once it is drawn. */
const OUTSIDE =
  /^(window|document|localStorage|sessionStorage|navigator|location|matchMedia|getComputedStyle|performance|Date)$/

/* So is the size and place of an element, wherever the element comes from. */
const MEASURES =
  /^(getBoundingClientRect|getClientRects|(offset|client|scroll)(Width|Height|Top|Left))$/

/** Whether `node` reads a ref or something else outside React. */
function readsOutside({ visitorKeys }, node) {
  if (node.type === 'Identifier') return OUTSIDE.test(node.name)
  if (node.type === 'MemberExpression' && !node.computed) {
    const { name } = node.property
    if (name === 'current' || MEASURES.test(name)) return true
    return readsOutside({ visitorKeys }, node.object)
  }
  // `const { scrollHeight } = element`
  if (node.type === 'ObjectPattern') {
    return node.properties.some(
      ({ key, value }) =>
        MEASURES.test(key?.name) ||
        (value && readsOutside({ visitorKeys }, value)),
    )
  }
  return (visitorKeys[node.type] ?? [])
    .flatMap((key) => node[key])
    .some((child) => child && readsOutside({ visitorKeys }, child))
}

/**
 * An effect that does nothing but set state, at once or after an `if`. The
 * component draws the old value first and the new one after it, which shows
 * as a flicker, and the two can come apart. One that measures the page or
 * reads the browser has nowhere else to do it. Reads inside a helper that is
 * called go unseen.
 */
const noCopiedState = {
  meta: { type: 'suggestion', schema: [] },
  create: (context) => ({
    CallExpression(node) {
      if (!/^use(Layout)?Effect$/.test(calledName(node))) return
      const effect = node.arguments[0]
      if (!/Function/.test(effect?.type)) return
      let sets = false
      const setsState = (expression) => {
        if (expression.type === 'LogicalExpression') {
          return setsState(expression.right)
        }
        const found =
          expression.type === 'CallExpression' &&
          isSetter(context.sourceCode, expression.callee)
        sets ||= found
        return found
      }
      const onlySets = (statement) => {
        switch (statement.type) {
          case 'BlockStatement':
            return statement.body.every(onlySets)
          case 'ExpressionStatement':
            return setsState(statement.expression)
          case 'IfStatement':
            return (
              onlySets(statement.consequent) &&
              (!statement.alternate || onlySets(statement.alternate))
            )
          case 'ReturnStatement':
            return !statement.argument
          case 'VariableDeclaration':
            return true
          default:
            return false
        }
      }
      const { body } = effect
      const only =
        body.type === 'BlockStatement' ? onlySets(body) : setsState(body)
      if (!only || !sets || readsOutside(context.sourceCode, body)) return
      context.report({
        node,
        message:
          'This effect only sets state from other state or props. Work the value out while drawing, set it where the change happens, or give the component a `key`.',
      })
    },
  }),
}

export default {
  rules: {
    'no-copied-state': noCopiedState,
    'no-native-tooltip': noNativeTooltip,
    'no-untranslated-copy': noUntranslatedCopy,
    'suppression-reason': suppressionReason,
  },
}
