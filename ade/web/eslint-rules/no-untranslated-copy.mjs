/**
 * Reports a text people read that has no translation call: JSX text, props
 * such as `title` and `aria-label`, and their like in objects. Code, ids,
 * class names, addresses and names of products are none.
 *
 * T3 Code's `no-untranslated-copy`, for ESLint (see `ade/NOTICE`), which also
 * looks into variables, short functions and joined strings. What it can't see:
 * a text in a list or under a name that doesn't say it is one.
 */

const WRAPPERS = new Set([
  'ChainExpression',
  'ParenthesizedExpression',
  'TSNonNullExpression',
  'TSAsExpression',
  'TSTypeAssertion',
  'TSSatisfiesExpression',
])
const unwrapExpression = (node) => {
  while (node && WRAPPERS.has(node.type)) node = node.expression
  return node ?? undefined
}
const getPropertyName = (node) =>
  !node
    ? undefined
    : node.type === 'Identifier' || node.type === 'PrivateIdentifier'
      ? node.name
      : node.type === 'Literal' && typeof node.value === 'string'
        ? node.value
        : undefined
const MESSAGE =
  'This text has no translation call. JSX text: <T>…</T>. A prop: gt`…` from useGT(). A constant: msg("…"), shown with useMessages(). See ade/web/LANGUAGES.md.'
/** Props and object keys whose texts people read. */
const COPY_NAMES = new Set([
  'alt',
  'aria-description',
  'aria-label',
  'aria-placeholder',
  'aria-roledescription',
  'aria-valuetext',
  'caption',
  'children',
  'description',
  'detail',
  'emptyState',
  'error',
  'heading',
  'headline',
  'hint',
  'label',
  'message',
  'notice',
  'placeholder',
  'subtitle',
  'summary',
  'text',
  'title',
  'tooltip',
])
const COPY_NAME_SUFFIX =
  /(?:Label|Title|Tooltip|Description|Placeholder|Hint|Heading|Message|Reason|Text)$/u
const COPY_CONSTANT =
  /(?:^|_)(?:TITLE|LABEL|TEXT|MESSAGE|HINT|DESCRIPTION|NOTICE|HEADLINE)$/u
const COPY_ATTRIBUTES = new Set([
  'alt',
  'aria-description',
  'aria-label',
  'aria-placeholder',
  'aria-roledescription',
  'aria-valuetext',
  'placeholder',
  'title',
])
/** Calls whose first arguments people read or hear. */
const COPY_CALLS = new Map([
  ['announce', 1],
  ['confirm', 1],
  ['alert', 2],
  ['prompt', 2],
])
/** Setters whose texts end up on the screen. */
const COPY_CALL_NAME =
  /^(?:set\w*(?:Error|Message|Notice|Status|Label|Title|Hint)|(?:report|show)\w*(?:Failure|Error|Notice)|on(?:Error|Failure))$/u
const ERROR_CLASS_NAME = /(?:Error|Refusal|Failure|Exception|Defect)$/u
/** Code, keys, or translated already. */
const NON_COPY_ELEMENTS = new Set([
  'T',
  'Var',
  'Num',
  'Currency',
  'DateTime',
  'RelativeTime',
  'code',
  'kbd',
  'pre',
  'samp',
  'script',
  'style',
  'Kbd',
  'KbdGroup',
])
/** Names of keys that are also words: a text when they stand alone. */
const KEY_NAMES = new Set([
  'Delete',
  'Down',
  'End',
  'Enter',
  'Home',
  'Left',
  'Option',
  'Right',
  'Space',
  'Tab',
  'Up',
])
/** Shown as they are in every language, and taken out before looking for words. */
const PROPER_NOUNS = [
  'iii',
  'ADE',
  'IDE',
  'LLM Router',
  'Judge',
  'GitHub',
  'GitLab',
  'Slack',
  'Notion',
  'Linear',
  'Jira',
  'Tailscale',
  'Docker',
  'Grafana',
  'WhatsApp',
  'Codex',
  'Claude',
  'Claude Code',
  'Cursor',
  'Grok',
  'Grok Build',
  'OpenCode',
  'Antigravity',
  'Kiro',
  'Pi',
  'Muse',
  'OpenAI',
  'Anthropic',
  'OpenRouter',
  'DeepSeek',
  'Ollama',
  'ElevenLabs',
  'macOS',
  'Windows',
  'Linux',
  'iOS',
  'Android',
  'Chrome',
  'Edge',
  'Firefox',
  'Safari',
  'Finder',
  'Bash',
  'JavaScript',
  'TypeScript',
  'Python',
  'Rust',
  'Java',
  'Ruby',
  'Swift',
  'Kotlin',
  'Markdown',
  'Mermaid',
  'Alt',
  'Backspace',
  'Cmd',
  'Ctrl',
  'Esc',
  'Shift',
  'PageUp',
  'PageDown',
]
const escapeRegExp = (text) => text.replace(/[.*+?^${}()|[\]\\]/gu, '\\$&')
const PROPER_NOUN_PATTERN = new RegExp(
  `(?<![\\p{L}\\d])(?:${PROPER_NOUNS.toSorted(
    (left, right) => right.length - left.length,
  )
    .map(escapeRegExp)
    .join('|')})(?![\\p{L}\\d])`,
  'gu',
)
const HAS_WORD = /\p{L}\p{L}/u
const URL_OR_PATH =
  /^(?:[a-z][a-z0-9+.-]*:\/\/|mailto:|data:|(?:\/|\.\.?\/|~\/|#)\S*$)/u
/** One word in small letters is an id or a command, not a sentence. */
const CODE_TOKEN = /^[a-z0-9@$_.:/=-][^\s]*$/u
/** PDF, JSON. */
const ACRONYM = /^[\p{Lu}\d][\p{Lu}\d+#.]*$/u
/** PageUp, OpenAI. */
const CAMEL_TOKEN = /^[\p{L}\d.]*\p{Ll}\p{Lu}[\p{L}\d.]*$/u
const TEMPLATE_PLACEHOLDER = /\{\{[^}]*\}\}/gu
const CLASS_CHARACTER = /[-:/[\]]/u
const isKey = (text) => KEY_NAMES.has(text) || PROPER_NOUNS.includes(text)
/** A list of Tailwind classes. */
const isClassList = (text) =>
  !/\p{Lu}/u.test(text) &&
  text.split(' ').every((token) => CLASS_CHARACTER.test(token))
const normalize = (raw) => raw.replace(/\s+/gu, ' ').trim()
const isCopy = (raw) => {
  const text = normalize(raw)
  if (!HAS_WORD.test(text) || URL_OR_PATH.test(text) || CODE_TOKEN.test(text))
    return false
  if (text === 'OK') return true
  // Keys pressed together: "Shift + Enter".
  const keys = text.split(/\s*\+\s*/u)
  if (keys.length > 1 && keys.every((key) => !key || isKey(key))) return false
  if (ACRONYM.test(text) || CAMEL_TOKEN.test(text)) return false
  if (isClassList(text)) return false
  return HAS_WORD.test(
    text.replace(TEMPLATE_PLACEHOLDER, ' ').replace(PROPER_NOUN_PATTERN, ' '),
  )
}
const leafText = (leaf) =>
  leaf.type === 'Literal'
    ? String(leaf.value)
    : leaf.type === 'TemplateLiteral'
      ? leaf.quasis.map((quasi) => quasi.value.cooked ?? '').join(' ')
      : ''
/** What a function returns is often CSS or a command; a sentence has a capital. */
const hasCapitalizedWord = (text) => /(?:^|\s)\p{Lu}\p{Ll}/u.test(text.trim())
const isErrorMessageGetter = (node) => {
  for (let current = node.parent; current; current = current.parent) {
    if (current.type === 'MethodDefinition') {
      return (
        current.kind === 'get' && getPropertyName(current.key) === 'message'
      )
    }
  }
  return false
}
const isLiteralUnion = (type) =>
  type.type === 'TSLiteralType' ||
  (type.type === 'TSUnionType' &&
    type.types.every(
      (member) =>
        member.type === 'TSLiteralType' ||
        member.type === 'TSNullKeyword' ||
        member.type === 'TSUndefinedKeyword',
    ))
const enclosingFunction = (node) => {
  for (let current = node.parent; current; current = current.parent) {
    if (
      current.type === 'FunctionDeclaration' ||
      current.type === 'FunctionExpression' ||
      current.type === 'ArrowFunctionExpression'
    ) {
      return current
    }
  }
  return undefined
}
const isCopyName = (name) => COPY_NAMES.has(name) || COPY_NAME_SUFFIX.test(name)
const calleeName = (callee) => {
  const node = unwrapExpression(callee)
  if (node === undefined) return undefined
  if (node.type === 'Identifier') return node.name
  if (node.type === 'MemberExpression') {
    return getPropertyName(node.property)
  }
  return undefined
}
const elementName = (node) => {
  const name = node.openingElement.name
  if (name.type === 'JSXIdentifier') return name.name
  if (name.type === 'JSXMemberExpression') return name.property.name
  return undefined
}
const nonCopyAncestors = (node) => {
  const names = new Set()
  for (let current = node.parent; current; current = current.parent) {
    if (current.type === 'JSXElement') {
      const name = elementName(current)
      if (name !== undefined && NON_COPY_ELEMENTS.has(name)) names.add(name)
    }
  }
  return names
}
const insideNonCopyElement = (node) => nonCopyAncestors(node).size > 0
const isPlainSentenceInCode = (ancestors, raw) => {
  const text = normalize(raw)
  return (
    ancestors.size === 1 &&
    ancestors.has('code') &&
    /^\p{Lu}[\p{L}\d ,.'!?]*$/u.test(text) &&
    text.includes(' ') &&
    isCopy(text)
  )
}
/** The texts an expression can become, through `? :` and `??`. */
const literalLeaves = (expression) => {
  const node = unwrapExpression(expression)
  if (node === undefined) return []
  const value = node
  switch (value.type) {
    case 'Literal':
      return typeof value.value === 'string' && isCopy(value.value)
        ? [value]
        : []
    case 'TemplateLiteral':
      return isCopy(
        value.quasis.map((quasi) => quasi.value.cooked ?? '').join(' '),
      )
        ? [value]
        : []
    case 'ConditionalExpression':
      return [
        ...literalLeaves(value.consequent),
        ...literalLeaves(value.alternate),
      ]
    case 'LogicalExpression':
      return value.operator === '&&'
        ? literalLeaves(value.right)
        : [...literalLeaves(value.left), ...literalLeaves(value.right)]
    case 'BinaryExpression':
      return value.operator === '+'
        ? [...literalLeaves(value.left), ...literalLeaves(value.right)]
        : []
    default:
      return []
  }
}
/** An error's own text is for logs; the screen words it where it shows it. */
const belongsToError = (object) => {
  const owner = object.parent
  return (
    owner?.type === 'NewExpression' &&
    object === owner.arguments[0] &&
    ERROR_CLASS_NAME.test(calleeName(owner.callee) ?? '')
  )
}

export default {
  meta: {
    type: 'suggestion',
    docs: {
      description:
        'Flag user-facing English that is not wrapped for translation: JSX text, copy props, and copy keys.',
    },
  },
  create(context) {
    const report = (node) => context.report({ node, message: MESSAGE })
    const reportLeaves = (expression) => {
      for (const leaf of literalLeaves(expression)) report(leaf)
    }
    const literalUnionAliases = new Set()
    const reportReturned = (value, owner) => {
      const type = owner?.returnType?.typeAnnotation
      const returnsKind =
        type !== undefined &&
        (isLiteralUnion(type) ||
          (type.type === 'TSTypeReference' &&
            type.typeName.type === 'Identifier' &&
            literalUnionAliases.has(type.typeName.name)))
      if (returnsKind) return
      for (const leaf of literalLeaves(value))
        if (hasCapitalizedWord(leafText(leaf))) report(leaf)
    }
    return {
      Program(node) {
        for (const statement of node.body) {
          const declaration =
            statement.type === 'ExportNamedDeclaration'
              ? statement.declaration
              : statement
          if (
            declaration?.type === 'TSTypeAliasDeclaration' &&
            isLiteralUnion(declaration.typeAnnotation)
          ) {
            literalUnionAliases.add(declaration.id.name)
          }
        }
      },
      JSXText(node) {
        const ancestors = nonCopyAncestors(node)
        if (
          ancestors.size === 0
            ? isCopy(node.value)
            : isPlainSentenceInCode(ancestors, node.value)
        ) {
          report(node)
        }
      },
      JSXExpressionContainer(node) {
        const parent = node.parent
        if (parent?.type !== 'JSXElement' && parent?.type !== 'JSXFragment')
          return
        if (insideNonCopyElement(node)) return
        reportLeaves(node.expression)
      },
      JSXAttribute(node) {
        if (node.name.type !== 'JSXIdentifier' || !isCopyName(node.name.name))
          return
        const value = node.value
        if (value?.type === 'Literal') reportLeaves(value)
        else if (value?.type === 'JSXExpressionContainer')
          reportLeaves(value.expression)
      },
      CallExpression(node) {
        const name = calleeName(node.callee)
        if (name === undefined) return
        if (name === 'setAttribute') {
          const attribute = unwrapExpression(node.arguments[0])
          if (
            attribute !== undefined &&
            attribute.type === 'Literal' &&
            typeof attribute.value === 'string' &&
            COPY_ATTRIBUTES.has(attribute.value)
          ) {
            reportLeaves(node.arguments[1])
          }
          return
        }
        const callee = unwrapExpression(node.callee)
        const isToast =
          name === 'toast' ||
          (callee.type === 'MemberExpression' && callee.object.name === 'toast')
        const copyArguments =
          (isToast ? 1 : COPY_CALLS.get(name)) ??
          (COPY_CALL_NAME.test(name) ? node.arguments.length : 0)
        for (const argument of node.arguments.slice(0, copyArguments))
          reportLeaves(argument)
      },
      // Label helpers: a function returning a sentence returns copy.
      ReturnStatement(node) {
        if (!isErrorMessageGetter(node))
          reportReturned(node.argument, enclosingFunction(node))
      },
      ArrowFunctionExpression(node) {
        if (node.expression) reportReturned(node.body, node)
      },
      VariableDeclarator(node) {
        if (node.id.type !== 'Identifier') return
        if (isCopyName(node.id.name) || COPY_CONSTANT.test(node.id.name))
          reportLeaves(node.init)
      },
      // `document.title = …`, `element.textContent = …`.
      AssignmentExpression(node) {
        const name = calleeName(node.left)
        if (
          name !== undefined &&
          (isCopyName(name) || name === 'textContent' || name === 'innerText')
        )
          reportLeaves(node.right)
      },
      Property(node) {
        if (node.parent?.type !== 'ObjectExpression' || node.computed) return
        const name = getPropertyName(node.key)
        if (name === undefined || !isCopyName(name)) return
        if (belongsToError(node.parent)) return
        reportLeaves(node.value)
      },
      // Defaults such as `emptyLabel = "No results"` are copy.
      AssignmentPattern(node) {
        if (node.left.type === 'Identifier' && isCopyName(node.left.name))
          reportLeaves(node.right)
      },
    }
  },
}
