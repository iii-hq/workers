/**
 * Reads rendered Markdown back from the page, as Markdown or as plain words.
 * Adapted from T3 Code's `markdownClipboard.ts` (see ade/NOTICE), cut down to
 * the inline content a table cell can hold.
 *
 * What the renderer draws in place of its Markdown says so in the page:
 * - `data-markdown-copy`: the Markdown a pill or a picture's chip stands for,
 *   with `data-copy-text` for its words where they are not what is shown
 * - `data-markdown-href`: the address of a link drawn as a button; empty on a
 *   control the reply never wrote as a link (inline code naming a file)
 */

interface Place {
  /** In a table cell a pipe is escaped and a line break is a `<br>`. */
  inCell?: boolean
  /** In a link's label a closing bracket would end the label. */
  inLink?: boolean
}

/** Drawn around the content, never part of it. */
const CHROME =
  'svg, [aria-hidden="true"], [role="alert"], .select-none, .sr-only, button:not([data-markdown-href])'

const EMPHASIS: Record<string, string> = { STRONG: '**', EM: '*', DEL: '~~' }

/** Prose that would read as Markdown once pasted: a backslash before
    punctuation, backticks, brackets, tags, entities, emphasis, strikethrough. */
const PROSE_MARKERS =
  /\\(?=[!-/:-@[-`{-~]|$)|[`[\]]|<(?=[A-Za-z/!?])|&(?=#?[A-Za-z0-9]+;)|\*+|_+|~+/g
const ESCAPED = /\\([!-/:-@[-`{-~])/g
/** One tilde strikes text out only when a second one closes it: "~5 min" stays. */
const TILDE_PAIR = /~\S(?:.*\S)?~/

const isElement = (node: Node): node is Element =>
  node.nodeType === Node.ELEMENT_NODE

/** The renderer shows raw HTML as text, each tag in a node of its own, and
    `<br>` is the only line break a Markdown table has. */
const isLineBreak = (node: Node): boolean =>
  node.nodeName === 'BR' ||
  (node.nodeType === Node.TEXT_NODE &&
    /^<br\s*\/?>$/i.test(node.nodeValue ?? ''))

const escapePipes = (text: string, { inCell }: Place) =>
  inCell ? text.replaceAll('|', '\\|') : text

function escapeProse(text: string, inLink = false, around = text): string {
  const strikes = TILDE_PAIR.test(around)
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
    if (match === '~' && !strikes) return match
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

function wrapInlineCode(code: string): string {
  const longest = Math.max(
    0,
    ...(code.match(/`+/g) ?? []).map((run) => run.length),
  )
  const fence = '`'.repeat(longest + 1)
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

const linkAddress = (link: Element): string =>
  link.getAttribute('data-markdown-href') ?? link.getAttribute('href') ?? ''

/** A footnote's reference is a link to the note, by the note's own name. */
const footnoteName = (link: Element): string | undefined =>
  /^#user-content-fn-(.+)$/.exec(linkAddress(link))?.[1]

function linkMarkdown(link: Element, place: Place): string {
  const note = footnoteName(link)
  if (note) return `[^${note}]`
  const href = linkAddress(link)
  const label = inlineMarkdown(link, { ...place, inLink: true })
  if (!href || !label) return label
  const shown = label.replace(ESCAPED, '$1')
  if (linksBare(link, shown, href)) return shown
  return `[${label}](${escapePipes(destination(href), place)})`
}

function nodeMarkdown(node: Node, place: Place): string {
  if (isLineBreak(node)) return place.inCell ? '<br>' : '\n'
  if (node.nodeType === Node.TEXT_NODE) {
    const around = node.parentNode?.textContent ?? undefined
    return escapePipes(
      escapeProse(node.nodeValue ?? '', place.inLink, around),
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
  const content = inlineMarkdown(node, place)
  const marker = content && (EMPHASIS[node.tagName] ?? '')
  return `${marker}${content}${marker}`
}

/** The Markdown of what an element holds. */
export function inlineMarkdown(element: Node, place: Place = {}): string {
  let out = ''
  for (const child of element.childNodes) {
    const next = nodeMarkdown(child, place)
    // "!" right before a link would turn it into a picture.
    if (next.startsWith('[') && /(?:^|[^\\])(?:\\\\)*!$/.test(out)) {
      out = `${out.slice(0, -1)}\\!`
    }
    out += next
  }
  return out
}

const LINE_BREAK = '\u0002'
/** A nonbreaking space in prose: HTML keeps it, plain text folds it. */
const PROSE_NBSP = '\u0003'

/** What a pill shows, its parts a space apart. One still looking up its name
    shows a cut id, so its Markdown says more. */
function pillText(pill: Element): string {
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
const codeText = (text: string): string =>
  text.replaceAll('\t', '    ').replace(/^ | $| (?= )/g, '\u00a0')

/** An element's words, one entry per line it shows, spaces folded. */
function textLines(element: Element): string[] {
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
        add(LINE_BREAK)
      } else if (child.nodeType === Node.TEXT_NODE) {
        const text = child.nodeValue ?? ''
        add(inCode ? codeText(text) : text.replaceAll('\u00a0', PROSE_NBSP))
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
    .split(LINE_BREAK)
    .map((line) => line.replace(/[ \t\n\r\f]+/g, ' ').replace(/^ | $/g, ''))
}

/** An element's words on one line. */
export const plainText = (element: Element): string =>
  textLines(element)
    .join(' ')
    .replaceAll(PROSE_NBSP, ' ')
    .replace(/ +/g, ' ')
    .replace(/^ | $/g, '')
    .replaceAll('\u00a0', ' ')

export const escapeHtml = (text: string): string =>
  text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')

/** An element's words as HTML: text and line breaks, no links or formatting. */
export const textHtml = (element: Element): string =>
  textLines(element)
    .map((line) =>
      escapeHtml(line.replaceAll(PROSE_NBSP, '\u00a0')).replaceAll(
        '\u00a0',
        '&nbsp;',
      ),
    )
    .join('<br>')
