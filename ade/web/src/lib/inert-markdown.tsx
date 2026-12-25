import { ArrowUpRight, ImageIcon } from '@iii-workers/icons'
import type { Element } from 'hast'
import { createContext, memo, type ReactNode, useContext, useMemo } from 'react'
import renderMarkdownTree, {
  type Components,
  type UrlTransform,
} from 'react-markdown'
import { CodeBlock, LANGUAGE_ALIASES } from '@/components/ui/CodeBlock'
import {
  codeFence,
  INLINE_CODE_CLASS,
  imageFileName,
  linkClassName,
  markdownComponents,
  remarkPlugins,
} from '@/lib/markdown'
import { highlightElements } from '@/lib/syntax'
import { cn } from '@/lib/utils'

interface InertMarkdownProps {
  children: string
  className?: string
  /** Pictures that belong to the text, as `data:` addresses by name: what
      `![](attachment:<name>)` shows. */
  attachments?: Readonly<Record<string, string>>
}

/** Longer text is shown as it is written. The parser takes four times as long
    for twice the text when that is full of `*a_`: more than half a second at
    this length, minutes at a hundred thousand characters. A page that shows
    several texts at once has to add them up itself. */
const FORMATTED_CHARS = 10_000
/** What one text may draw, counted in its parsed tree and not guessed from its
    characters: ten thousand of them can make half a million elements. */
const ELEMENTS = 1_500
/** Cells of all tables in one text. A row of one `|` is filled up to the width
    of its table. A larger table alone is shown as it is written, not the text
    around it. */
const TABLE_CELLS = 600
/** Code in colours, of all blocks in one text. */
const COLOURED_CHARS = 5_000
/** Where a tag becomes more than one element here: a link has its arrow, a
    missing picture its icon and link, a cell its box, a code block its head. */
const DRAWN: Record<string, number> = {
  a: 5,
  img: 12,
  table: 5,
  th: 2,
  td: 2,
  pre: 20,
}

/** Where a link in the text may lead, on a click. */
const WEB_LINK = /^(?:https?:\/\/|mailto:)/i
/** A picture that is in the text itself. No drawing (SVG): three thousand
    characters of one can describe a billion elements. */
const OWN_PICTURE = /^data:image\/(?:png|jpe?g|gif|webp)[;,]/i
/** Where the bytes of such a picture begin. They count as no text and are not
    parsed. */
const PICTURE_START = /data:image\/(?:png|jpe?g|gif|webp);base64,/gi
const isBase64 = (code: number) =>
  (code >= 97 && code <= 122) ||
  (code >= 65 && code <= 90) ||
  // 0 to 9 and the slash before them, plus, equals.
  (code >= 47 && code <= 57) ||
  code === 43 ||
  code === 61

const NO_ATTACHMENTS: Readonly<Record<string, string>> = {}
const Attachments = createContext(NO_ATTACHMENTS)
/** A link in a link is no HTML: a picture in one is only its name. */
const InsideLink = createContext(false)

/* Pictures decide for themselves below. Any other address that is no web link
   goes: a path, a fragment, a file or an `iii:` reference. */
const urlTransform: UrlTransform = (url, key) =>
  key === 'src' || (key === 'href' && WEB_LINK.test(url)) ? url : ''

function InertPicture({ src, alt }: { src: string; alt: string }) {
  const attachments = useContext(Attachments)
  const insideLink = useContext(InsideLink)
  const own = /^attachment:/i.test(src) ? attached(attachments, src) : src
  if (own !== undefined && OWN_PICTURE.test(own)) {
    return <img className="chat-prose-image" src={own} alt={alt} />
  }
  const inFile = /^(?:data|attachment):/i.test(src)
  const host = webHost(src)
  const name = alt || short(imageFileName(inFile ? '' : src, 'picture'))
  const why = /^attachment:/i.test(src)
    ? 'picture missing from this file'
    : inFile
      ? 'only PNG, JPEG, GIF and WebP pictures are shown here'
      : host !== null
        ? `picture on ${short(host)}, not loaded`
        : 'picture not loaded: it is in another file'
  const label = (
    <>
      <ImageIcon
        aria-hidden
        className="mr-1 inline size-4 align-text-bottom text-ink-faint"
      />
      {name} ({why})
    </>
  )
  if (insideLink || host === null) return <span>{label}</span>
  return <WebLink href={webAddress(src) ?? ''}>{label}</WebLink>
}

/** What is shown of a name or host: five hundred pictures can share one
    address, and each would write it out. */
const short = (text: string) =>
  text.length > 100 ? `${text.slice(0, 100)}…` : text

/** `//host/a.png` is on the web too. */
function webAddress(src: string): string | null {
  if (src.startsWith('//')) return `https:${src}`
  return /^https?:\/\//i.test(src) ? src : null
}

/** The host a click would ask, without the name before an `@`. */
function webHost(src: string): string | null {
  const address = webAddress(src)
  try {
    return address === null ? null : new URL(address).host
  } catch {
    return null
  }
}

function attached(
  attachments: Readonly<Record<string, string>>,
  src: string,
): string | undefined {
  const written = src.slice('attachment:'.length)
  // The parser writes a space in the name as %20.
  let name = written
  try {
    name = decodeURIComponent(written)
  } catch {
    // Not encoded after all.
  }
  if (Object.hasOwn(attachments, name)) return attachments[name]
  return Object.hasOwn(attachments, written) ? attachments[written] : undefined
}

function WebLink({ href, children }: { href: string; children?: ReactNode }) {
  return (
    <a
      href={href}
      title={short(href)}
      className={linkClassName}
      target="_blank"
      rel="noopener noreferrer"
    >
      <InsideLink.Provider value={true}>{children}</InsideLink.Provider>
      <ArrowUpRight aria-hidden className="inline size-4 align-text-bottom" />
    </a>
  )
}

const components: Components = {
  ...markdownComponents,
  a: ({ href, children }) =>
    href ? <WebLink href={href}>{children}</WebLink> : <span>{children}</span>,
  img: ({ src, alt }) => (
    <InertPicture src={typeof src === 'string' ? src : ''} alt={alt ?? ''} />
  ),
  code: ({ className, children }) => (
    <code className={cn(INLINE_CODE_CLASS, className)}>{children}</code>
  ),
  // A diagram stays its source: drawing one runs a library over the text.
  pre: ({ node, children }) => {
    const fence = codeFence(node)
    return fence ? (
      <CodeBlock code={fence.source} language={fence.language} />
    ) : (
      <pre>{children}</pre>
    )
  },
}

/** What is used here of a node of the parsed Markdown. */
interface MarkdownNode {
  type: string
  value?: string
  children?: MarkdownNode[]
  align?: unknown[] | null
  position?: { start?: { offset?: number }; end?: { offset?: number } }
}

/** Puts a table's source in its place once its cells would swamp the page:
    decided here, before each missing cell becomes an element. */
function remarkTableLimit() {
  return (tree: MarkdownNode, file: { value?: unknown }) => {
    const source = String(file.value ?? '')
    let left = TABLE_CELLS
    const walk = (parent: MarkdownNode) => {
      parent.children = parent.children?.flatMap((node): MarkdownNode[] => {
        if (node.type !== 'table') {
          walk(node)
          return [node]
        }
        const rows = node.children ?? []
        const columns = rows.reduce(
          (most, row) => Math.max(most, row.children?.length ?? 0),
          node.align?.length ?? 0,
        )
        const cells = columns * rows.length
        if (cells <= left) {
          left -= cells
          return [node]
        }
        const { start, end } = node.position ?? {}
        const note: MarkdownNode = {
          type: 'paragraph',
          children: [
            {
              type: 'text',
              value:
                'This table is too large to draw, so it is shown as it is written.',
            },
          ],
        }
        return [
          note,
          { type: 'code', value: source.slice(start?.offset, end?.offset) },
        ]
      })
    }
    walk(tree)
  }
}

const inertRemarkPlugins = [...remarkPlugins, remarkTableLimit]

/** What is used here of a node of the tree that is drawn. */
interface DrawnNode {
  type: string
  tagName?: string
  value?: string
  properties?: Record<string, unknown>
  children?: DrawnNode[]
}

/** Puts the bytes of the pictures back where the parser found their marks: in
    an address, or in code that shows one. */
function rehypeBytes(restore: (text: string) => string) {
  return (tree: DrawnNode) => {
    const open = [tree]
    for (let node = open.pop(); node; node = open.pop()) {
      if (node.value !== undefined) node.value = restore(node.value)
      for (const [name, value] of Object.entries(node.properties ?? {})) {
        if (node.properties && typeof value === 'string')
          node.properties[name] = restore(value)
        // The language of a code block is one of several names.
        else if (node.properties && Array.isArray(value))
          node.properties[name] = value.map((own) =>
            typeof own === 'string' ? restore(own) : own,
          )
      }
      open.push(...(node.children ?? []))
    }
  }
}

/** The text with a short mark in place of each picture's bytes. */
function withoutBytes(text: string) {
  const mark = `bytes${Math.random().toString(36).slice(2)}n`
  const bytes: string[] = []
  let parsed = ''
  let from = 0
  let marked = 0
  for (const start of text.matchAll(PICTURE_START)) {
    const first = start.index + start[0].length
    // No pattern: one runs out of memory at some millions of characters.
    let end = first
    while (end < text.length && isBase64(text.charCodeAt(end))) end++
    if (end - first < 100) continue
    const own = `${mark}${bytes.length}n`
    parsed += text.slice(from, first) + own
    marked += own.length
    bytes.push(text.slice(first, end))
    from = end
  }
  parsed += text.slice(from)
  const marks = new RegExp(`${mark}(\\d+)n`, 'gi')
  // Many places can show one picture, and all of them share its text.
  const restored = new Map<string, string>()
  const restore = (part: string) => {
    if (!part.toLowerCase().includes(mark)) return part
    const whole =
      restored.get(part) ??
      part.replace(marks, (_, at: string) => bytes[Number(at)])
    restored.set(part, whole)
    return whole
  }
  return { parsed, chars: parsed.length - marked, restore }
}

class TooManyElements extends Error {}

/** Counts what the text will draw before React draws it, and refuses more than
    `ELEMENTS`. Colours come last: code keeps them while there is room. */
function rehypeLimit(found: { html: boolean }) {
  return (tree: DrawnNode) => {
    let left = ELEMENTS
    let chars = 0
    const take = (elements: number) => {
      left -= elements
      if (left < 0) throw new TooManyElements()
    }
    const blocks: { code: DrawnNode; plain: number; coloured: number }[] = []
    const open = [tree]
    for (let node = open.pop(); node; node = open.pop()) {
      if (node.type === 'raw') found.html = true
      if (node.type === 'element') take(DRAWN[node.tagName ?? ''] ?? 1)
      const fence =
        node.tagName === 'pre' ? codeFence(node as Element) : undefined
      if (fence && node.children) {
        const plain = highlightElements(fence.source, 'text')
        take(plain)
        chars += fence.source.length
        const language = fence.language ?? 'text'
        const coloured =
          chars > COLOURED_CHARS
            ? Number.POSITIVE_INFINITY
            : highlightElements(
                fence.source,
                Object.hasOwn(LANGUAGE_ALIASES, language)
                  ? LANGUAGE_ALIASES[language]
                  : language,
              )
        blocks.push({ code: node.children[0], plain, coloured })
      } else open.push(...[...(node.children ?? [])].reverse())
    }
    for (const { code, plain, coloured } of blocks) {
      if (coloured - plain <= left) left -= coloured - plain
      // Without its language it has no colours.
      else code.properties = {}
    }
  }
}

/** The text as it is written, and why. */
function AsWritten({ text, why }: { text: string; why: string }) {
  return (
    <>
      <p className="mb-2 text-xs text-ink-faint">{why}</p>
      <pre className="whitespace-pre-wrap break-words font-code text-xs text-ink">
        {text}
      </pre>
    </>
  )
}

function inertTree(text: string): ReactNode {
  const found = { html: false }
  try {
    const { parsed, chars, restore } = withoutBytes(text)
    if (chars > FORMATTED_CHARS) {
      return (
        <AsWritten
          text={text}
          why="This text is long, so it is shown as it is written."
        />
      )
    }
    const tree = renderMarkdownTree({
      children: parsed,
      urlTransform,
      remarkPlugins: inertRemarkPlugins,
      rehypePlugins: [
        [rehypeBytes, restore],
        [rehypeLimit, found],
      ],
      components,
    })
    if (!found.html) return tree
    return (
      <>
        {tree}
        <p className="mt-2 text-xs text-ink-faint">
          HTML in this text is shown as it is written.
        </p>
      </>
    )
  } catch (error) {
    // Two thousand lists in each other are more than the parser can follow.
    return (
      <AsWritten
        text={text}
        why={
          error instanceof TooManyElements
            ? 'This text has too many parts to format, so it is shown as it is written.'
            : 'This text could not be formatted, so it is shown as it is written.'
        }
      />
    )
  }
}

/**
 * Markdown from a file nobody vouches for, shown without a click on it: it
 * reads as text and does nothing by itself. No mention is looked up, no file
 * or storage reference opens, and the only pictures drawn are PNG, JPEG, GIF
 * and WebP ones in the text (`data:`) or handed over with it. Every other
 * picture is its name and the reason, one from the web also a link. A link
 * leads only to the web or to a mail address, on a click.
 *
 * It does not hold up the page either: a table of too many cells, a text that
 * would draw more than 1,500 elements, and one over ten thousand characters
 * are shown as they are written. A page with a longer text hands it over in
 * parts. HTML in the text is shown as it is written, with a line that says so.
 *
 * `Markdown` is for chats, where all of that is wanted.
 */
export const InertMarkdown = memo(function InertMarkdown({
  children,
  className,
  attachments,
}: InertMarkdownProps) {
  const tree = useMemo(() => inertTree(children), [children])
  return (
    <Attachments.Provider value={attachments ?? NO_ATTACHMENTS}>
      <div className={cn('text-ink', className)}>{tree}</div>
    </Attachments.Provider>
  )
})
