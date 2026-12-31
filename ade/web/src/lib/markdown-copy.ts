/**
 * Reads what a line of rendered Markdown holds back from the page, as Markdown
 * or as plain words. Adapted from T3 Code's `markdownClipboard.ts` (see
 * ade/NOTICE). Tables are in `table-copy.ts`, a marked part of a chat in
 * `markdown-selection.ts`.
 *
 * What the renderer draws in place of its Markdown says so in the page:
 * - `data-markdown-copy`: the Markdown a pill, a picture's chip or a diagram
 *   stands for, with `data-copy-text` for its words where they are not what
 *   is shown
 * - `data-markdown-href`: the address of a link drawn as a button; empty on a
 *   control the reply never wrote as a link (inline code naming a file)
 */

interface Place {
  /** In a table cell a pipe is escaped and a line break is a `<br>`. */
  inCell?: boolean
  /** In a link's label a closing bracket would end the label. */
  inLink?: boolean
}

/** Drawn around the content, never part of it; also a footnote's way back. */
export const CHROME =
  'svg, [aria-hidden="true"], [role="alert"], .select-none, .sr-only, button:not([data-markdown-href]), a[href^="#user-content-fnref-"], [data-markdown-note-title]'

const EMPHASIS: Record<string, string> = { STRONG: '**', EM: '*', DEL: '~~' }

/** Prose that would read as Markdown once pasted: a backslash before
    punctuation, backticks, brackets, tags, entities, emphasis, strikethrough. */
const PROSE_MARKERS =
  /\\(?=[!-/:-@[-`{-~]|$)|[`[\]]|<(?=[A-Za-z/!?])|&(?=#?[A-Za-z0-9]+;)|\*+|_+|~+/g
const ESCAPED = /\\([!-/:-@[-`{-~])/g
/** One tilde strikes text out only when a second one closes it: "~5 min" stays. */
const hasTildePair = (text: string): boolean =>
  text.split('\n').some((line) => {
    const open = line.search(/~\S/)
    if (open < 0) return false
    let close = line.lastIndexOf('~')
    while (close > open + 1 && /\s/.test(line[close - 1])) {
      close = line.lastIndexOf('~', close - 1)
    }
    return close > open + 1
  })

/** Words as Markdown that says just them. */
export const wordsMarkdown = (words: string): string => escapeProse(words)

export const isElement = (node: Node): node is Element =>
  node.nodeType === Node.ELEMENT_NODE

/** The renderer shows raw HTML as text, each tag in a node of its own, and
    `<br>` is the only line break a Markdown table has. */
export const isLineBreak = (node: Node): boolean =>
  node.nodeName === 'BR' ||
  (node.nodeType === Node.TEXT_NODE &&
    /^<br\s*\/?>$/i.test(node.nodeValue ?? ''))

const escapePipes = (text: string, { inCell }: Place) =>
  inCell ? text.replaceAll('|', '\\|') : text

function escapeProse(
  text: string,
  inLink = false,
  strikes = () => hasTildePair(text),
): string {
  return text.replace(PROSE_MARKERS, (match, offset: number) => {
    const before = text[offset - 1]
    const after = text[offset + match.length]
    // The text's edge may touch another marker, so it counts as neither.
    const between = (pattern: RegExp) =>
      before !== undefined &&
      after !== undefined &&
      pattern.test(before) &&
      pattern.test(after)
    if (match === ']' && !inLink) return match
    if (match === '~' && !strikes()) return match
    if (/[*_~]/.test(match[0]) && between(/\s/)) return match
    if (match[0] === '_' && between(/[\p{L}\p{N}]/u)) return match
    return match.replace(/[\s\S]/g, '\\$&')
  })
}

/** An address as a link's destination: spaces and brackets would end it. */
const destination = (href: string): string =>
  href
    .replace(/[ \p{Cc}]/gu, (char) => encodeURIComponent(char))
    .replace(/[\\()]/g, '\\$&')
    .replace(/&(?=#?[A-Za-z0-9]+;)/g, '&amp;')

export const pictureMarkdown = (alt: string, src: string): string =>
  `![${escapeProse(alt, true)}](${destination(src)})`

const longestBackticks = (code: string): number =>
  Math.max(0, ...(code.match(/`+/g) ?? []).map((run) => run.length))

/** A code block whose fence is longer than any inside it. */
export function codeFence(code: string, language = ''): string {
  const fence = '`'.repeat(Math.max(3, longestBackticks(code) + 1))
  return `${fence}${language}\n${code}\n${fence}`
}

function wrapInlineCode(code: string): string {
  const fence = '`'.repeat(longestBackticks(code) + 1)
  // CommonMark strips one edge space from code that has both.
  const spaced = /^ .*[^ ].* $/.test(code)
  const pad = spaced || code.startsWith('`') || code.endsWith('`') ? ' ' : ''
  return `${fence}${pad}${code}${pad}${fence}`
}

function codeMarkdown(content: string, place: Place): string {
  if (!content) return ''
  return wrapInlineCode(escapePipes(content.replace(/\n/g, ' '), place))
}

const parseUrl = (url: string): string | null =>
  URL.canParse(url) ? new URL(url).href : null

/** Whether GFM links the address by itself, with nothing beside it to absorb. */
function linksBare(link: Element, shown: string, href: string): boolean {
  const web =
    /^https?:\/\/[^\s\p{C}<>`"\\|]+(?<![?!.,:*_~';)])$/iu.test(shown) &&
    parseUrl(shown) === parseUrl(href)
  const mail =
    href === `mailto:${shown}` &&
    /^[\w.+-]+@[\w-]+(?:\.[\w-]+)+(?<=[a-zA-Z])$/.test(shown)
  if (!web && !mail) return false
  if (link.parentElement && link.parentElement.tagName in EMPHASIS) return false
  const { previousSibling: before, nextSibling: after } = link
  if (before && (isElement(before) || !/[\s(>]$/.test(before.nodeValue ?? '')))
    return false
  if (!after) return true
  if (isElement(after)) return false
  const text = after.nodeValue ?? ''
  return after.nextSibling
    ? /^(?:[?!.,:]*\s|<)/.test(text)
    : /^[?!.,:]*(?:\s|$)/.test(text)
}

export const linkAddress = (link: Element): string =>
  link.getAttribute('data-markdown-href') ?? link.getAttribute('href') ?? ''

/** The address of a note holds its name encoded: `gr%C3%B6sse`. */
function noteName(encoded: string | undefined): string | undefined {
  try {
    return encoded && decodeURIComponent(encoded)
  } catch {
    return encoded
  }
}

/** A footnote's reference is a link to the note, by the note's own name. */
const footnoteName = (link: Element): string | undefined =>
  noteName(/^#user-content-fn-(.+)$/.exec(linkAddress(link))?.[1])

function linkMarkdown(link: Element, place: Place): string {
  const note = footnoteName(link)
  if (note) return `[^${note}]`
  const href = linkAddress(link)
  const label = inlineMarkdown(link.childNodes, { ...place, inLink: true })
  if (!href || !label) return label
  const shown = label.replace(ESCAPED, '$1')
  // A label with something bold or in code in it says more than its address.
  const isPlain = link.querySelector('strong, em, del, code') === null
  if (isPlain && linksBare(link, shown, href)) return shown
  return `[${label}](${escapePipes(destination(href), place)})`
}

function nodeMarkdown(
  node: Node,
  place: Place,
  strikes: () => boolean,
): string {
  if (node.nodeName === 'BR' && !place.inCell) {
    // Two spaces make the break; the text after it brings the line's end.
    return node.nextSibling?.nodeValue?.startsWith('\n') ? '  ' : '  \n'
  }
  if (isLineBreak(node)) return '<br>'
  if (node.nodeType === Node.TEXT_NODE) {
    return escapePipes(
      escapeProse(node.nodeValue ?? '', place.inLink, strikes),
      place,
    )
  }
  if (!isElement(node)) return ''
  const source = node.getAttribute('data-markdown-copy')
  if (source !== null) return escapePipes(source, place)
  if (node.matches(CHROME)) return ''
  switch (node.tagName) {
    case 'CODE':
      return codeMarkdown(node.textContent ?? '', place)
    case 'IMG':
      return escapePipes(
        pictureMarkdown(
          node.getAttribute('alt') ?? '',
          node.getAttribute('src') ?? '',
        ),
        place,
      )
    case 'A':
    case 'BUTTON':
      return linkMarkdown(node, place)
  }
  return emphasized(node.tagName, node.childNodes, place)
}

function emphasized(
  tagName: string,
  nodes: Iterable<Node>,
  place: Place,
): string {
  const content = inlineMarkdown(nodes, place)
  const marker = EMPHASIS[tagName]
  const words = content.trim()
  if (!marker || !words) return content
  // A space inside the markers, left by a cut, would end the emphasis.
  return content.replace(words, () => `${marker}${words}${marker}`)
}

/** The Markdown of a line's nodes. */
export function inlineMarkdown(
  nodes: Iterable<Node>,
  place: Place = {},
): string {
  let out = ''
  const line = [...nodes]
  // Asked at the first "~", once for the line: its pair can be in another node.
  let pair: boolean | undefined
  const strikes = () => {
    pair ??= hasTildePair(line.map((node) => node.textContent).join(''))
    return pair
  }
  for (let at = 0; at < line.length; at++) {
    const node = line[at]
    // `__a__**b**`: the markers between two alike would run together.
    const alike = [node]
    while (
      node.nodeName in EMPHASIS &&
      line[at + 1]?.nodeName === node.nodeName
    ) {
      alike.push(line[++at])
    }
    const next =
      alike.length > 1
        ? emphasized(
            node.nodeName,
            alike.flatMap((one) => [...one.childNodes]),
            place,
          )
        : nodeMarkdown(node, place, strikes)
    // "!" right before a link would turn it into a picture.
    if (next.startsWith('[') && out.endsWith('!')) {
      const backslashes = /\\*$/.exec(out.slice(-9, -1))?.[0].length ?? 0
      if (backslashes % 2 === 0) out = `${out.slice(0, -1)}\\!`
    }
    out += next
  }
  return out
}

/** What a pill shows, its parts a space apart. One still looking up its name
    shows a cut id, so its Markdown says more. */
export function pillText(pill: Element): string {
  const text = pill.getAttribute('data-copy-text')
  if (text !== null) return text
  const unnamed = '[data-mention-state]:not([data-mention-state="ready"])'
  if (pill.querySelector(unnamed)) {
    return pill.getAttribute('data-markdown-copy') ?? ''
  }
  const shown = (element: Element): string => {
    const parts = [...element.children].filter(
      (part) => !part.matches('svg, [aria-hidden="true"]'),
    )
    return parts.length > 0
      ? parts.map(shown).join(' ')
      : (element.textContent ?? '')
  }
  return shown(pill)
}

/** Code keeps the spaces HTML would fold: at its edges and repeated ones. */
export const codeText = (text: string): string =>
  text.replaceAll('\t', '    ').replace(/^ | $| (?= )/g, '\u00a0')

/** An element's words on one line. */
export function plainText(element: Element): string {
  let out = ''
  let afterPicture = false
  const add = (text: string) => {
    if (!text) return
    out += text
    afterPicture = false
  }
  const collect = (node: Node, inCode: boolean) => {
    for (const child of node.childNodes) {
      // In code `<br>` is the text itself.
      if (!inCode && isLineBreak(child)) {
        add(' ')
      } else if (child.nodeType === Node.TEXT_NODE) {
        const text = child.nodeValue ?? ''
        add(inCode ? codeText(text) : text.replaceAll('\u00a0', ' '))
      } else if (isElement(child)) {
        if (child.matches('img, [data-image-chip]')) {
          const label =
            child.getAttribute('data-copy-text') ?? child.getAttribute('alt')
          if (!label) continue
          // Badges side by side are "build coverage", not "buildcoverage".
          add(afterPicture ? ` ${label}` : label)
          afterPicture = true
        } else if (child.hasAttribute('data-markdown-copy')) {
          add(pillText(child))
        } else if (footnoteName(child)) {
          // Bracketed, so a note on "12" doesn't read as "121".
          add(`[${footnoteName(child)}]`)
        } else if (!child.matches(CHROME)) {
          collect(child, inCode || child.tagName === 'CODE')
        }
      }
    }
  }
  collect(element, false)
  return out
    .replace(/[ \t\n\r\f]+/g, ' ')
    .replace(/^ | $/g, '')
    .replaceAll('\u00a0', ' ')
}

export const escapeHtml = (text: string): string =>
  text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
