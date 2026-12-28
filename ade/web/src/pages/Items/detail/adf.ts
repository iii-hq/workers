/**
 * Atlassian's document format, as Jira gives a text: a tree as JSON. It
 * becomes the tree that Markdown is drawn from (mdast), so it looks like
 * everybody else's words. What isn't known here keeps its words and loses
 * only its looks.
 */
export interface AdfNode {
  type: string
  text: string
  content: AdfNode[]
  marks: Record<string, unknown>[]
  attrs: Record<string, unknown>
}

/** As much of mdast as is needed here. */
export interface TreeNode {
  type: string
  children?: TreeNode[]
  [more: string]: unknown
}

/** Nobody writes lists that deep, and drawing them would stop the page. */
const DEEPEST = 24

/** Cells a document may add by letting others cover several places. */
const MOST_FILLERS = 1_000
let fillersLeft = MOST_FILLERS

const textOf = (value: unknown): string =>
  typeof value === 'string' || typeof value === 'number' ? String(value) : ''
const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
const objectsIn = (value: unknown) =>
  Array.isArray(value) ? value.filter(isObject) : []

/** Strangers write these: every field is there from here on, as it should be. */
const tidy = (node: Record<string, unknown>): AdfNode => ({
  type: textOf(node.type),
  text: textOf(node.text),
  content: objectsIn(node.content).map(tidy),
  marks: objectsIn(node.marks),
  attrs: isObject(node.attrs) ? node.attrs : {},
})

/** `null` when it isn't such a document. */
export function readAdf(value: string): AdfNode | null {
  try {
    const doc: unknown = JSON.parse(value)
    return isObject(doc) && doc.type === 'doc' ? tidy(doc) : null
  } catch {
    return null
  }
}
const words = (value: string): TreeNode => ({ type: 'text', value })
const strong = (value: string): TreeNode => ({
  type: 'strong',
  children: [words(value)],
})
const paragraph = (children: TreeNode[]): TreeNode => ({
  type: 'paragraph',
  children,
})
const linkTo = (children: TreeNode[], url: string): TreeNode[] =>
  /^(?:https?|mailto):/i.test(url)
    ? [{ type: 'link', url, children }]
    : children

const LOOKS: Record<string, string> = {
  strong: 'strong',
  em: 'emphasis',
  strike: 'delete',
}

function marked({ text, marks }: AdfNode): TreeNode[] {
  const names = new Set(marks.map(({ type }) => textOf(type)))
  let node: TreeNode = names.has('code')
    ? { type: 'inlineCode', value: text }
    : words(text)
  for (const name of names) {
    const look = LOOKS[name]
    if (look) node = { type: look, children: [node] }
  }
  const link = marks.find(({ type }) => type === 'link')?.attrs
  return isObject(link) ? linkTo([node], textOf(link.href)) : [node]
}

function dayOf(timestamp: unknown): string {
  const at = new Date(Number(timestamp))
  return Number.isNaN(at.getTime()) ? '' : at.toISOString().slice(0, 10)
}

/** The files themselves aren't in the text, only that there is one. */
const fileNode = (attrs: Record<string, unknown>): TreeNode => ({
  type: 'emphasis',
  children: [words(`(${textOf(attrs.alt) || 'a file'}, on the service)`)],
})

function cardNodes({ url, data }: Record<string, unknown>): TreeNode[] {
  const about = isObject(data) ? data : {}
  const address = textOf(url) || textOf(about.url) || textOf(about.name)
  return address ? linkTo([words(address)], address) : []
}

/** `null`: it isn't something within a line. */
function inline(node: AdfNode): TreeNode[] | null {
  const { attrs } = node
  switch (node.type) {
    case 'text':
      return marked(node)
    case 'hardBreak':
      return [{ type: 'break' }]
    case 'mention':
      return [strong(textOf(attrs.text) || 'somebody')]
    case 'emoji':
      return [words(textOf(attrs.text) || textOf(attrs.shortName))]
    case 'date':
      return [words(dayOf(attrs.timestamp))]
    case 'status':
      return [strong(textOf(attrs.text).trim())]
    case 'inlineCard':
      return cardNodes(attrs)
    case 'mediaInline':
      return [fileNode(attrs)]
    default:
      return null
  }
}

const wordsIn = ({ type, value, children = [] }: TreeNode): string =>
  type === 'break' ? '\n' : textOf(value) || children.map(wordsIn).join('')

/** Without any looks. */
export function plainWords(node: AdfNode): string {
  const { type, text, content, attrs } = node
  const line = type === 'media' ? [fileNode(attrs)] : inline(node)
  if (line) return line.map(wordsIn).join('')
  if (type === 'blockCard' || type === 'embedCard')
    return cardNodes(attrs).map(wordsIn).join('')
  const inner = content.map(plainWords).join(' ')
  return [textOf(attrs.title), text || inner || textOf(attrs.text)]
    .filter(Boolean)
    .join(' ')
}

/** Parts within a line stand together, everything else by itself. */
function flow(nodes: readonly AdfNode[], depth: number): TreeNode[] {
  if (depth > DEEPEST) {
    const left = nodes.map(plainWords).join(' ').trim()
    return left ? [paragraph([words(left)])] : []
  }
  const parts: TreeNode[] = []
  let line: TreeNode[] = []
  const end = () => {
    while (line.at(-1)?.type === 'break') line.pop()
    if (line.length > 0) parts.push(paragraph(line))
    line = []
  }
  for (const node of nodes) {
    const within = inline(node)
    if (within) line.push(...within)
    else {
      end()
      parts.push(...block(node, depth))
    }
  }
  end()
  return parts
}

/** What stands within one line, also when there are blocks in it. */
const lineOf = (nodes: readonly AdfNode[], depth: number): TreeNode[] =>
  flow(nodes, depth).flatMap((part, at) => [
    ...(at > 0 ? [{ type: 'break' }] : []),
    ...(part.type === 'paragraph' ? (part.children ?? []) : [part]),
  ])

/** What is in a part of a list or a table; anything else stands in for one. */
const inside = (node: AdfNode, ...parts: string[]): AdfNode[] =>
  parts.includes(node.type) ? node.content : [node]

const item = (children: TreeNode[], checked?: boolean): TreeNode => ({
  type: 'listItem',
  // Else its paragraphs would run into one another.
  spread: children.filter(({ type }) => type === 'paragraph').length > 1,
  ...(checked === undefined ? {} : { checked }),
  children,
})

/** A list of tasks can stand in another one, beside its tasks. */
function tasks({ content }: AdfNode, depth: number): TreeNode {
  const children: TreeNode[] = []
  for (const one of content) {
    const last = children.at(-1)
    if (one.type !== 'taskList')
      children.push(
        item(
          flow(inside(one, 'taskItem', 'blockTaskItem'), depth + 1),
          one.attrs.state === 'DONE',
        ),
      )
    else if (last) last.children?.push(...block(one, depth + 1))
    else children.push(item(block(one, depth + 1)))
  }
  return { type: 'list', ordered: false, spread: false, children }
}

function table({ content }: AdfNode, depth: number): TreeNode[] {
  /** For each column, how many more rows a cell from above covers. */
  const covered: number[] = []
  const rows = content.map((line) => {
    const row: TreeNode[] = []
    const fill = () => {
      fillersLeft -= 1
      row.push({ type: 'tableCell', children: [] })
    }
    const gaps = () => {
      while (fillersLeft > 0 && (covered[row.length] ?? 0) > 0) {
        covered[row.length] -= 1
        fill()
      }
    }
    for (const cell of inside(line, 'tableRow')) {
      const { attrs } = cell
      gaps()
      const wide = Math.min(50, Math.max(1, Number(attrs.colspan) || 1))
      const high = Math.max(1, Number(attrs.rowspan) || 1)
      const within = inside(cell, 'tableCell', 'tableHeader')
      covered[row.length] = high - 1
      row.push({ type: 'tableCell', children: lineOf(within, depth + 1) })
      for (let at = 1; at < wide && fillersLeft > 0; at += 1) {
        covered[row.length] = high - 1
        fill()
      }
    }
    gaps()
    return { type: 'tableRow', children: row }
  })
  if (rows.length === 0) return []
  const isHead = content[0].content.every(({ type }) => type === 'tableHeader')
  const width = rows[0].children.length
  // The first row is always drawn as the head: without one it stays empty.
  const head: TreeNode = {
    type: 'tableRow',
    children: Array.from({ length: width }, () => ({
      type: 'tableCell',
      children: [],
    })),
  }
  return [{ type: 'table', children: isHead ? rows : [head, ...rows] }]
}

function block(node: AdfNode, depth: number): TreeNode[] {
  const { attrs, content } = node
  const list = (more: object): TreeNode[] => [
    {
      type: 'list',
      ordered: false,
      spread: false,
      ...more,
      children: content.map((one) =>
        item(flow(inside(one, 'listItem', 'decisionItem'), depth + 1)),
      ),
    },
  ]
  switch (node.type) {
    case 'paragraph':
      return flow(content, depth)
    case 'heading': {
      const level = Math.min(6, Math.max(1, Number(attrs.level) || 1))
      return [
        { type: 'heading', depth: level, children: lineOf(content, depth) },
      ]
    }
    case 'bulletList':
    case 'decisionList':
      return list({})
    case 'orderedList': {
      const start = Number(attrs.order ?? 1)
      return list({ ordered: true, start: Number.isInteger(start) ? start : 1 })
    }
    case 'taskList':
      return [tasks(node, depth)]
    case 'codeBlock':
      return [
        {
          type: 'code',
          lang: textOf(attrs.language) || null,
          value: content.map(plainWords).join(''),
        },
      ]
    case 'blockquote':
    case 'panel':
      return [{ type: 'blockquote', children: flow(content, depth + 1) }]
    case 'rule':
      return [{ type: 'thematicBreak' }]
    case 'table':
      return table(node, depth)
    case 'expand':
    case 'nestedExpand': {
      const title = textOf(attrs.title).trim()
      const inside = flow(content, depth + 1)
      return title ? [paragraph([strong(title)]), ...inside] : inside
    }
    case 'media':
      return [paragraph([fileNode(attrs)])]
    case 'blockCard':
    case 'embedCard':
      return [paragraph(cardNodes(attrs))]
    default: {
      const own = node.text || textOf(attrs.text)
      const more = flow(content, depth + 1)
      return own ? [paragraph([words(own)]), ...more] : more
    }
  }
}

/** `null` when it isn't such a document. */
export function adfTree(value: string): TreeNode | null {
  fillersLeft = MOST_FILLERS
  try {
    const doc = readAdf(value)
    return doc && { type: 'root', children: flow(doc.content, 0) }
  } catch {
    // So deep that even its plain words can't be put together.
    return null
  }
}
