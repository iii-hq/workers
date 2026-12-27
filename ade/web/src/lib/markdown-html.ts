import {
  CHROME,
  codeText,
  escapeHtml,
  isElement,
  isLineBreak,
  linkAddress,
  pillText,
} from '@/lib/markdown-copy'

/** Formatting that means the same anywhere; the page's other tags are its look. */
const KEPT_TAGS = 'strong, em, del, sup'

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
  if (node.hasAttribute('data-markdown-copy')) return escapeHtml(pillText(node))
  if (node.matches(CHROME)) return ''
  const tag = node.tagName.toLowerCase()
  switch (tag) {
    case 'br':
      return '<br>'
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
  return node.matches(KEPT_TAGS) ? `<${tag}>${content}</${tag}>` : content
}

const nodesHtml = (nodes: Iterable<Node>): string =>
  [...nodes].map(nodeHtml).join('')

/** Rendered Markdown as HTML to paste elsewhere: links and formatting, without
    the chat's own classes, buttons and icons. */
export const cleanHtml = (nodes: Iterable<Node>): string =>
  nodesHtml(nodes).replace(NAMES_SIDE_BY_SIDE, '$1 ').replaceAll(NAME_EDGE, '')
