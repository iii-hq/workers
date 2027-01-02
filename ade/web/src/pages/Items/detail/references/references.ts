import type { Item } from '../../types'
import type { TreeNode } from '../adf'
import { gitHubReferenceAutolinks } from './github'
import { gitLabReferenceAutolinks } from './gitlab'

/** `#123`, `@name` or a commit, as its service makes a link of it. */
export interface Reference {
  /** Where `text` starts in what was searched. */
  index: number
  text: string
  /** Can be shorter than `text`, as for a commit. */
  label: string
  url: string
  kind: 'reference' | 'commit' | 'mention'
}

const FINDERS: Record<
  string,
  (text: string, repository: string) => Reference[]
> = {
  github: gitHubReferenceAutolinks,
  gitlab: gitLabReferenceAutolinks,
}

const ENTITY = /^&(?:#\d+|#x[\da-f]+|[a-z][a-z\d]*);/i

/**
 * Where in `words` a sign was written with a backslash, as in `\#12`: they no
 * longer say so themselves. Both are read side by side.
 */
function escapedIn(words: string, source: string): Set<number> {
  const escaped = new Set<number>()
  let at = 0
  for (let from = 0; at < words.length && from < source.length; ) {
    const entity = ENTITY.exec(source.slice(from, from + 40))?.[0]
    if (entity && !words.startsWith(entity, at)) {
      from += entity.length
      at += (words.codePointAt(at) ?? 0) > 0xffff ? 2 : 1
    } else if (source[from] === '\\' && source[from + 1] === words[at]) {
      if ('#@!['.includes(words[at])) escaped.add(at)
      from += 2
      at += 1
    } else {
      // What belongs to a quote or a list stands only in the source.
      if (source[from] === words[at]) at += 1
      from += 1
    }
  }
  return escaped
}

function cut(value: string, found: Reference[]): TreeNode[] {
  const parts: TreeNode[] = []
  let from = 0
  const words = (to: number) => {
    if (to > from) parts.push({ type: 'text', value: value.slice(from, to) })
  }
  for (const { index, text, label, url } of found) {
    words(index)
    parts.push({
      type: 'link',
      url,
      children: [{ type: 'text', value: label }],
      // Small words within a sentence: without the arrow of a link.
      data: { hProperties: { 'data-reference': '' } },
    })
    from = index + text.length
  }
  words(value.length)
  return parts
}

type Position = { start: { offset?: number }; end: { offset?: number } }

/**
 * Makes links of what the service of an item does, in its own texts. Code and
 * links stay as they are. `null` where nothing is known of the service.
 */
export function referencesIn({
  provider,
  scope,
  url,
}: Pick<Item, 'provider' | 'scope' | 'url'>) {
  const find = FINDERS[provider]
  if (!find || !URL.canParse(url)) return null
  const { origin, pathname } = new URL(url)
  const repository = `${origin}/${scope}`
  // A service can stand below a path of its host.
  const below = pathname.toLowerCase().indexOf(`/${scope}/`.toLowerCase())
  const base = origin + pathname.slice(0, Math.max(0, below))
  const plugin = () => (root: unknown, file: { value: unknown }) => {
    const source = String(file.value)
    const partsOf = (node: TreeNode): TreeNode[] => {
      if (node.type === 'link' || node.type === 'linkReference') return [node]
      if (node.children) node.children = node.children.flatMap(partsOf)
      if (node.type !== 'text') return [node]
      const value = String(node.value)
      const found = find(value, repository)
      if (found.length === 0) return [node]
      const { start, end } = (node.position ?? {}) as Partial<Position>
      const written = source.slice(start?.offset, end?.offset)
      // Without a place of its own, as beside an e-mail address, in doubt no link.
      const escaped = node.position ? [...escapedIn(value, written)] : null
      const isMeant = ({ index, text }: Reference) =>
        escaped
          ? !escaped.some((at) => at >= index && at < index + text.length)
          : !written.includes(`\\${text}`)
      return cut(
        value,
        found
          .filter(isMeant)
          .map((one) => ({ ...one, url: base + one.url.slice(origin.length) })),
      )
    }
    partsOf(root as TreeNode)
  }
  return { key: `${provider} ${base} ${scope}`, plugin }
}
