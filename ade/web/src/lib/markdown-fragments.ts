/*
 * Adapted from T3 Code (https://github.com/pingdotgg/t3code), commit
 * 80e9d12fb79da1dd5dabd1a97feb81691b08996b,
 * apps/web/src/components/chat/markdownFragments.ts and `githubHeadingSlug` in
 * packages/shared/src/markdownStreamBlocks.ts.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * Changed here: a link only ever leads to a place in its own text. Every reply
 * with footnotes has the same ids, so a search through the page would end in
 * another one.
 */

/** What the renderer puts before a footnote's id, and this before a heading's:
 *  no text can take an id the console uses itself. */
const PREFIX = 'user-content-'

/** `[data-markdown]` marks one text: its links and their targets. */
export function fragmentTarget(
  link: HTMLElement,
  href: string,
): HTMLElement | null {
  // A heading's id is in plain letters, a footnote's is written as its link is.
  const written = href.slice(1)
  let plain = written
  try {
    plain = decodeURIComponent(written)
  } catch {
    // A stray %: only as it is written.
  }
  const root = link.closest('[data-markdown]')
  const withId = Array.from(
    root?.querySelectorAll<HTMLElement>('[id]') ?? [],
  ).filter((element) => element.closest('[data-markdown]') === root)
  // A footnote's link is written with its whole id, and a heading can be called
  // like it.
  const isNote = link.matches('[data-footnote-ref], [data-footnote-backref]')
  const ids = [plain, written]
  if (!isNote) ids.unshift(`${PREFIX}${plain}`)
  for (const id of ids) {
    const target = withId.find((element) => element.id === id)
    if (target) return target
  }
  return null
}

interface Node {
  type?: string
  tagName?: string
  value?: unknown
  properties?: Record<string, unknown>
  children?: Node[]
}

const textOf = (node: Node): string =>
  node.type === 'text'
    ? String(node.value ?? '')
    : (node.children?.map(textOf).join('') ?? '')

/** As GitHub does it: letters, digits, `_` and `-`, the spaces as hyphens. */
const slugOf = (text: string): string =>
  text
    .trim()
    .toLowerCase()
    .replace(/[^\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control} -]/gu, '')
    .replace(/ /g, '-')

/** Gives every heading the id that a link to it is written with. */
export function rehypeHeadingIds() {
  return (tree: Node) => {
    const taken = new Set<unknown>()
    // Where the count of a name goes on: a long text has some of them often.
    const counts = new Map<string, number>()
    const reserve = (node: Node) => {
      taken.add(node.properties?.id)
      node.children?.forEach(reserve)
    }
    reserve(tree)
    const visit = (node: Node) => {
      if (!/^h[1-6]$/.test(node.tagName ?? '')) {
        node.children?.forEach(visit)
        return
      }
      const slug = slugOf(textOf(node))
      if (!slug || node.properties?.id !== undefined) return
      let id = `${PREFIX}${slug}`
      let count = counts.get(slug) ?? 0
      while (taken.has(id)) id = `${PREFIX}${slug}-${++count}`
      counts.set(slug, count)
      taken.add(id)
      node.properties = { ...node.properties, id }
    }
    visit(tree)
  }
}
