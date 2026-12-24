import { Children, isValidElement, type ReactNode } from 'react'
import renderMarkdownTree from 'react-markdown'
import remarkGfm from 'remark-gfm'

/** Elements that sit inside a word or a sentence; any other stands apart. */
const INLINE = new Set(['a', 'code', 'del', 'em', 'input', 'strong', 'sup'])

function words(node: ReactNode): string {
  if (typeof node === 'string' || typeof node === 'number') return String(node)
  if (Array.isArray(node)) return Children.toArray(node).map(words).join('')
  if (!isValidElement<{ children?: ReactNode; alt?: string }>(node)) return ''
  if (node.type === 'pre') return ' Code block. '
  const text = node.type === 'img' ? node.props.alt : words(node.props.children)
  return typeof node.type === 'string' && INLINE.has(node.type)
    ? (text ?? '')
    : ` ${text ?? ''} `
}

/**
 * Markdown as one line to be spoken: the words a reader sees, without the
 * marks, and a code block only named.
 */
export function markdownPlainText(markdown: string): string {
  const tree = renderMarkdownTree({
    children: markdown,
    remarkPlugins: [remarkGfm],
  })
  return words(tree).replace(/\s+/g, ' ').trim()
}
