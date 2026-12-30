import {
  CHROME,
  codeText,
  escapeHtml,
  isElement,
  isLineBreak,
  linkAddress,
  pillText,
} from '@/lib/markdown-copy'

/** Tags that mean the same anywhere; the page's others are its look. */
const KEPT_TAGS =
  'p, h1, h2, h3, h4, h5, h6, ul, ol, li, blockquote, strong, em, del, sup, table, thead, tbody, tfoot, tr, th, td'

/** On a task's item in a copy: what its checkbox said. */
export const TASK = 'data-task'

export function alignOf(cell: HTMLTableCellElement | undefined): string {
  const align = cell?.style.textAlign || cell?.getAttribute('align') || ''
  return /^(?:left|center|right)$/.test(align) ? align : ''
}

export const codeHtml = (code: string): string =>
  `<pre><code>${escapeHtml(code)}</code></pre>`

/** Around a picture's name, so that two side by side get a space between. */
const NAME_EDGE = '\ufdd0'
const NAMES_SIDE_BY_SIDE = new RegExp(
  `${NAME_EDGE}((?:<[^>]*>)*)${NAME_EDGE}`,
  'g',
)

const pictureName = (name: string) =>
  name && `${NAME_EDGE}${escapeHtml(name)}${NAME_EDGE}`

function nodeHtml(node: Node): string {
  if (!isElement(node)) {
    // A table cell shows its line breaks as the tag they were written with.
    if (isLineBreak(node) && node.parentElement?.closest('th, td'))
      return '<br>'
    return escapeHtml(node.nodeValue ?? '')
  }
  // Also a picture the person hasn't loaded: pasted, an <img> would ask its host.
  if (node.matches('[data-image-chip]')) return pictureName(pillText(node))
  if (node.hasAttribute('data-markdown-copy')) {
    const words = pillText(node)
    return node.tagName === 'FIGURE' ? codeHtml(words) : escapeHtml(words)
  }
  if (node.matches(CHROME)) return ''
  const tag = node.tagName.toLowerCase()
  switch (tag) {
    case 'br':
    case 'hr':
      return `<${tag}>`
    case 'pre':
      return codeHtml(node.textContent ?? '')
    case 'code':
      return `<code>${escapeHtml(codeText(node.textContent ?? ''))}</code>`
    case 'img': {
      const src = node.getAttribute('src') ?? ''
      const alt = node.getAttribute('alt') ?? ''
      return /^https?:/i.test(src)
        ? `<img src="${escapeHtml(src)}" alt="${escapeHtml(alt)}">`
        : pictureName(alt)
    }
  }
  const content = nodesHtml(node.childNodes)
  if (tag === 'a' || tag === 'button') {
    const href = linkAddress(node)
    // A file's path or a place on this page leads nowhere elsewhere.
    return /^(?:https?|mailto):/i.test(href)
      ? `<a href="${escapeHtml(href)}">${content}</a>`
      : content
  }
  const note = node.getAttribute('data-markdown-note')
  if (note) {
    const title = escapeHtml(note[0].toUpperCase() + note.slice(1))
    return `<blockquote><p><strong>${title}</strong></p>${content}</blockquote>`
  }
  if (!node.matches(KEPT_TAGS)) return content
  const task = node.getAttribute(TASK)
  return `<${tag}${attributesOf(node)}>${task ? `[${task}] ` : ''}${content}</${tag}>`
}

function attributesOf(node: Element): string {
  // Without it a pasted table has no lines.
  if (node.tagName === 'TABLE') return ' border="1"'
  if (node.tagName === 'LI' && node.hasAttribute('value')) {
    return ` value="${node.getAttribute('value')}"`
  }
  const align = node.matches('th, td') && alignOf(node as HTMLTableCellElement)
  return align ? ` style="text-align:${align}"` : ''
}

const nodesHtml = (nodes: Iterable<Node>): string =>
  [...nodes].map(nodeHtml).join('')

/** Rendered Markdown as HTML to paste elsewhere: links and formatting, without
    the chat's own classes, buttons and icons. */
export const cleanHtml = (nodes: Iterable<Node>): string =>
  nodesHtml(nodes).replace(NAMES_SIDE_BY_SIDE, '$1 ').replaceAll(NAME_EDGE, '')
