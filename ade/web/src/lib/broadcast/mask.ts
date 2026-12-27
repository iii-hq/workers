/*
 * From T3 Code (`apps/web/src/hooks/useBroadcastMode.ts`): it paints over
 * what `sensitiveFinder` finds and leaves the page's text as it is, so copied
 * and sent text stays the same. Changed here: which elements make one line;
 * and what only the browser itself shows (a tooltip, where a link leads) is
 * emptied for as long as it is on.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import broadcastCss from './broadcast.css?inline'
import type { Span } from './sensitive'

/** Elements that don't end a line. A highlighter or bold text cuts a detail
 *  into several of them: `ana@example` `.` `com`. */
const INLINE = new Set(
  'a abbr b bdi bdo cite code data del dfn em font i ins kbd mark q s samp small span strong sub sup textPath time tspan u var wbr'.split(
    ' ',
  ),
)
const HIGHLIGHT = 'broadcast'
/** Drawn by the browser where no style reaches: a tooltip, the address of the
 *  link under the pointer, an empty field's hint. */
const UNSTYLED = ['title', 'href', 'placeholder'] as const
/** Where a covered link seems to lead: copied, dragged or opened from the
 *  browser's menu it says nothing, not even where this console is. */
const NOWHERE = 'about:blank'

// Firefox opens a link on `keypress`.
const OPENS = ['click', 'auxclick', 'keydown', 'keypress']

const isElement = (node: unknown): node is Element =>
  (node as Node | null)?.nodeType === Node.ELEMENT_NODE
const isShadowRoot = (node: Node): node is ShadowRoot =>
  node.nodeType === Node.DOCUMENT_FRAGMENT_NODE && 'host' in node
type Field = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement
const isField = (node: Node): node is Field =>
  isElement(node) && /^(?:input|textarea|select)$/.test(node.localName)
const shownIn = (field: Field): string =>
  'selectedOptions' in field
    ? [...field.selectedOptions].map((option) => option.text).join('\n')
    : field.value

const isInline = (node: Node): boolean =>
  isElement(node) && INLINE.has(node.localName)

/** An address writes `@` as `%40`. */
function decoded(value: string): string {
  try {
    return decodeURIComponent(value)
  } catch {
    return value
  }
}

// What was typed as a password stays one when its field starts to show it,
// also when the masks start anew for another word.
const secret = new WeakSet<Element>()

interface Part {
  node: Node
  start: number
  end: number
}

/** The text of `root` as its reader sees it: inline elements joined, any
 *  other one a line break, since its text is a line of its own. */
function lineText(root: Node): { text: string; parts: Part[] } {
  const parts: Part[] = []
  let text = ''
  const collect = (node: Node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      const start = text.length
      text += node.nodeValue
      parts.push({ node, start, end: text.length })
    } else if (node === root || isInline(node)) {
      for (let child = node.firstChild; child; child = child.nextSibling)
        collect(child)
    } else if (isElement(node)) text += '\n'
  }
  collect(root)
  return { text, parts }
}

/** Hide what `find` finds in `doc`, now and as it changes, until the answer
 *  is called. */
export function maskDocument(
  doc: Document,
  find: (text: string) => Span[],
): () => void {
  const view = doc.defaultView as (Window & typeof globalThis) | null
  if (!view) return () => {}
  const registry = view.CSS?.highlights
  const mask = registry ? new Highlight() : undefined
  if (registry && mask) {
    mask.priority = 2147483647
    registry.set(HIGHLIGHT, mask)
  }
  const sheet = new CSSStyleSheet()
  sheet.replaceSync(broadcastCss)
  const has = (text: string) => find(text).length > 0

  interface Painted {
    range: StaticRange
    owner: Element | null
  }
  const observers = new Map<Document | ShadowRoot, MutationObserver>()
  const ranges = new Map<Node, Painted[]>()
  // What was taken from an element. The attribute stays, without it: so a link
  // is still one, and a page that changes or removes it is seen doing so.
  const taken = new WeakMap<Element, Map<string, string>>()
  const robbed = new Set<WeakRef<Element>>()
  // Changes made here that `onChanges` hasn't been told of yet: any other one
  // is the page's.
  const written = new WeakMap<Element, Map<string, number>>()
  // A link whose address is back for the click it is getting.
  const opening = new Set<Element>()
  const dirty = new Set<Node>()

  const queue = (container: Node | null) => {
    let line = container
    while (line?.parentNode && isInline(line)) line = line.parentNode
    if (line) dirty.add(line)
  }

  const clearRanges = (root: Node) => {
    for (const { range, owner } of ranges.get(root) ?? []) {
      mask?.delete(range)
      owner?.removeAttribute('data-broadcast-highlight')
    }
    ranges.delete(root)
  }

  const paint = (root: Node) => {
    const { text, parts } = lineText(root)
    if (!mask) {
      if (isElement(root) && !isField(root))
        root.toggleAttribute(
          'data-broadcast-mask',
          has(text) || parts.some(({ node }) => has(node.nodeValue ?? '')),
        )
      return
    }
    const painted: Painted[] = []
    const cover = ({ node }: Part, startOffset: number, endOffset: number) => {
      const range = new StaticRange({
        startContainer: node,
        startOffset,
        endContainer: node,
        endOffset,
      })
      mask.add(range)
      const owner =
        node.parentElement ?? (isShadowRoot(root) ? root.host : null)
      owner?.toggleAttribute('data-broadcast-highlight', true)
      painted.push({ range, owner })
    }
    let index = 0
    for (const [start, end] of find(text)) {
      while (index < parts.length) {
        const part = parts[index]
        if (part.start >= end) break
        if (part.end > start && part.end > part.start) {
          const from = Math.max(0, start - part.start)
          cover(part, from, Math.min(part.end, end) - part.start)
        }
        if (part.end >= end) break
        index++
      }
    }
    // Two neighbours with a gap between them (an address, then a count) are
    // one word up there, which may hide nothing: each is read alone too.
    if (parts.length > 1)
      for (const part of parts)
        for (const [start, end] of find(part.node.nodeValue ?? ''))
          cover(part, start, end)
    // The words in an SVG's <title> are a tooltip.
    if (isElement(root) && root.localName === 'title')
      root.parentElement?.toggleAttribute(
        'data-broadcast-tip',
        painted.length > 0,
      )
    if (painted.length > 0) ranges.set(root, painted)
  }

  const flush = () => {
    for (const root of dirty) clearRanges(root)
    for (const root of dirty) if (root.isConnected) paint(root)
    dirty.clear()
    // A component that sets up its shadow root late replaces the sheets there.
    for (const root of observers.keys())
      if (!root.adoptedStyleSheets.includes(sheet))
        root.adoptedStyleSheets = [...root.adoptedStyleSheets, sheet]
  }

  const scanField = (node: Node) => {
    if (!isField(node)) return
    if (node.type === 'password') secret.add(node)
    node.toggleAttribute(
      'data-broadcast-mask',
      (secret.has(node) && node.value !== '') || has(shownIn(node)),
    )
  }

  const write = (node: Element, name: string, value: string) => {
    const counts = written.get(node) ?? new Map<string, number>()
    written.set(node, counts.set(name, (counts.get(name) ?? 0) + 1))
    node.setAttribute(name, value)
  }

  const take = (node: Element) => {
    if (opening.has(node)) return
    for (const name of UNSTYLED) {
      const value = node.getAttribute(name)
      if (!value || !has(decoded(value))) continue
      // An icon's `<use>` has one too, which shows nowhere.
      if (name === 'href' && !/^(?:a|area)$/.test(node.localName)) continue
      const own = taken.get(node) ?? new Map<string, string>()
      if (own.size === 0) robbed.add(new WeakRef(node))
      taken.set(node, own.set(name, value))
      write(node, name, name === 'href' ? NOWHERE : '')
    }
  }

  /** The page has written or removed what was taken: its word counts. */
  const letGo = (node: Element, name: string) => {
    const counts = written.get(node)
    const mine = counts?.get(name) ?? 0
    if (mine > 0) counts?.set(name, mine - 1)
    else taken.get(node)?.delete(name)
  }

  /** A link still opens, by a click, a middle click or Enter: its address is
   *  back until the browser has seen the event. */
  const onOpen = (event: Event) => {
    if (event instanceof view.KeyboardEvent && event.key !== 'Enter') return
    const link = event
      .composedPath()
      .filter(isElement)
      .find(
        (node) =>
          node.getAttribute('href') === NOWHERE && taken.get(node)?.has('href'),
      )
    const href = link && taken.get(link)?.get('href')
    if (!link || !href) return
    opening.add(link)
    write(link, 'href', href)
    view.setTimeout(() => {
      opening.delete(link)
      if (observers.size > 0) take(link)
    })
  }

  const visit = (root: Node) => {
    const walker = doc.createTreeWalker(
      root,
      NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT,
    )
    for (let node: Node | null = root; node; node = walker.nextNode()) {
      if (node.nodeType === Node.TEXT_NODE) queue(node.parentNode)
      else if (isElement(node)) {
        if (ranges.has(node)) dirty.add(node)
        scanField(node)
        if (node.isConnected) take(node)
        const shadow = node.shadowRoot
        if (shadow && node.isConnected && !observers.has(shadow))
          observe(shadow)
        if (shadow && !node.isConnected && observers.has(shadow)) {
          disconnect(shadow)
          visit(shadow)
        }
      }
    }
  }

  const onInput = (event: Event) => {
    if (isElement(event.target)) scanField(event.target)
  }

  const onChanges = (changes: MutationRecord[]) => {
    for (const change of changes) {
      if (change.type === 'characterData') queue(change.target.parentNode)
      else if (change.type === 'attributes') {
        const node = change.target as Element
        if (change.attributeName) letGo(node, change.attributeName)
        take(node)
        scanField(change.target)
      } else {
        queue(change.target)
        change.removedNodes.forEach(visit)
        change.addedNodes.forEach(visit)
        scanField(change.target)
      }
    }
    flush()
  }

  function observe(root: Document | ShadowRoot) {
    const observer = new MutationObserver(onChanges)
    observers.set(root, observer)
    root.adoptedStyleSheets = [...root.adoptedStyleSheets, sheet]
    const container = root === doc ? doc.body : root
    observer.observe(container, {
      subtree: true,
      childList: true,
      characterData: true,
      attributeFilter: ['value', 'type', ...UNSTYLED],
    })
    // After it: what is taken here is then seen as taken here.
    visit(container)
    root.addEventListener('input', onInput, true)
    // A field may get its old value back on blur without an input event.
    root.addEventListener('focusout', onInput)
  }

  function disconnect(root: Document | ShadowRoot) {
    // What the page did in this very moment counts too.
    for (const { attributeName, target } of observers
      .get(root)
      ?.takeRecords() ?? [])
      if (attributeName) letGo(target as Element, attributeName)
    observers.get(root)?.disconnect()
    observers.delete(root)
    root.adoptedStyleSheets = root.adoptedStyleSheets.filter((s) => s !== sheet)
    root.removeEventListener('input', onInput, true)
    root.removeEventListener('focusout', onInput)
    for (const masked of root.querySelectorAll('[data-broadcast-mask]'))
      masked.removeAttribute('data-broadcast-mask')
    for (const tip of root.querySelectorAll('[data-broadcast-tip]'))
      tip.removeAttribute('data-broadcast-tip')
  }

  // A shadow root made after its host is on the page changes nothing an
  // observer sees.
  const proto = view.Element.prototype
  const attachShadow = proto.attachShadow
  const attachAndObserve: typeof attachShadow = function (this: Element, init) {
    const shadow = attachShadow.call(this, init)
    if (this.isConnected && this.ownerDocument === doc) observe(shadow)
    return shadow
  }
  proto.attachShadow = attachAndObserve

  observe(doc)
  flush()
  for (const type of OPENS) doc.addEventListener(type, onOpen, true)
  return () => {
    for (const type of OPENS) doc.removeEventListener(type, onOpen, true)
    for (const root of [...observers.keys()]) disconnect(root)
    for (const root of [...ranges.keys()]) clearRanges(root)
    for (const ref of robbed) {
      const node = ref.deref()
      for (const [name, value] of (node && taken.get(node)) ?? [])
        node?.setAttribute(name, value)
    }
    if (proto.attachShadow === attachAndObserve)
      proto.attachShadow = attachShadow
    registry?.delete(HIGHLIGHT)
  }
}
