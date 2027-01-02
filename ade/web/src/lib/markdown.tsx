import { PreviewCard } from '@base-ui/react/preview-card'
import {
  ChevronRight,
  CircleAlert,
  Flag,
  Globe,
  ImageIcon,
  ImageOff,
  Info,
  Sparkles,
  TriangleAlert,
} from '@iii-workers/icons'
import type { Element, Root, RootContent, Text } from 'hast'
import {
  Children,
  type ComponentPropsWithoutRef,
  createContext,
  isValidElement,
  type MouseEvent,
  memo,
  type ReactElement,
  type ReactNode,
  useContext,
  useId,
  useMemo,
  useState,
} from 'react'
import { createPortal } from 'react-dom'
// The synchronous renderer is a plain function (no hooks): options in, a
// React element out, which is what lets a parsed reply be kept and reused.
import renderMarkdownTree, {
  type Components,
  defaultUrlTransform,
  type UrlTransform,
} from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { InlinePicture } from '@/components/chat/InlinePicture'
import {
  FileMentionPill,
  PathMark,
} from '@/components/chat/lexical/FileMentionNode'
import { FunctionMentionPill } from '@/components/chat/lexical/FunctionMentionNode'
import { SlashCommandPill } from '@/components/chat/lexical/SlashCommandNode'
import {
  ContextChip,
  ContextChipLabel,
  FileName,
  SharedNames,
} from '@/components/chat/mentions/ContextChip'
import { WorkerMentionPill } from '@/components/chat/mentions/WorkerMentionPill'
import { PlacedChip } from '@/components/chat/PlacedChips'
import { Button } from '@/components/shadcn/button'
import { CodeBlock } from '@/components/ui/CodeBlock'
import { InlineFileMark } from '@/components/ui/InlineFileMark'
import { Kbd } from '@/components/ui/Kbd'
import {
  MermaidDiagram,
  MermaidStreamingContext,
} from '@/components/ui/MermaidDiagram'
import { Pressable } from '@/components/ui/Pressable'
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableFooter,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
} from '@/components/ui/Table'
import {
  CHIP_MARK_CLASS,
  OPEN,
  rehypeChipMarks,
} from '@/lib/attachments/chip-marks'
import { fenceTitle, LINES } from '@/lib/fence-title'
import { sharedNames } from '@/lib/file-label'
import {
  type FileMentionRef,
  parseFileMentionInner,
} from '@/lib/file-mention-token'
import { useOpenMessageFile } from '@/lib/file-navigation'
import { treeRuns } from '@/lib/find-text'
import { inlineCodeKind, inlineFileIcon } from '@/lib/inline-code-kind'
import {
  markdownFileLinkError,
  parseMarkdownFileLink,
} from '@/lib/markdown-file-link'
import { fragmentTarget, rehypeHeadingIds } from '@/lib/markdown-fragments'
import { type NoteKind, remarkNotes } from '@/lib/markdown-notes'
import { rehypeTags } from '@/lib/markdown-tags'
import { findMentions } from '@/lib/mentions/token'
import { NEUTRAL_SURFACE } from '@/lib/neutral-surface'
import { remotePictureHost } from '@/lib/remote-picture'
import { SKILL_PREFIX, SKILL_TOKEN_SOURCE } from '@/lib/slash-commands'
import {
  openStorageLink,
  parseStorageLink,
  type StorageLink,
  storageLinkLabel,
} from '@/lib/storage-link'
import {
  type BlockRange,
  createStreamingMarkdown,
  type ParsedMarkdown,
} from '@/lib/streaming-markdown'
import { cn } from '@/lib/utils'

interface MarkdownProps {
  children: string
  className?: string
  streaming?: boolean
}

/* Matches `@fn(<id>)` (id excludes whitespace and `)`), `#file(<path>)`
   (path excludes `)` — file names may carry spaces) or a `/skill:<id>`
 invocation (the composer's own token shape, see `slash-commands`).
 Tolerates trailing punctuation outside the parens / after the id. The
 pattern is intentionally defensive: we never accept arbitrary content
 inside the parens, so the pill can't be smuggled into otherwise-safe
 markdown. */
const MENTION_RE = new RegExp(
  String.raw`@fn\(([^)\s]+)\)|#file\(([^)]+)\)|${SKILL_TOKEN_SOURCE}`,
  'g',
)

/* Inline rehype plugin: walks the hast tree and splits any `text` node that
 contains `@fn(<id>)`, `#file(<path>)` or `/skill:<id>` into a mix of
 leftover text + a marker `span` element carrying the mention payload. The
 actual pill rendering happens in the `span` component override below.
 Code / pre subtrees stay verbatim; anchors are skipped to avoid nesting
 interactive mentions inside links. */
/** Transform prose mentions into pills while leaving literal code and link labels intact. */
function rehypeFnMention() {
  return (tree: Root) => walk(tree)
}

/** Rewrite mention text without creating nested interactive elements or modifying code blocks. */
function walk(node: Root | Element): void {
  if (
    node.type === 'element' &&
    (node.tagName === 'code' || node.tagName === 'pre' || node.tagName === 'a')
  ) {
    return
  }
  const children = node.children as RootContent[]
  for (let i = 0; i < children.length; i++) {
    const child = children[i]
    if (child.type === 'text') {
      const parts = splitMention(child.value)
      if (parts.length > 0) {
        children.splice(i, 1, ...parts)
        i += parts.length - 1
      }
    } else if (child.type === 'element') {
      walk(child)
    }
  }
}

/* hast's `className` lands as either `string[]` or a space-joined `string`,
 depending on how it was parsed. Extract the fence language from either shape.
   (Typed `unknown` on purpose: current @types/hast declares only the array
 shape, but the string shape still occurs at runtime.) */
function codeLanguage(node: Element): string | undefined {
  const cls: unknown = node.properties?.className
  const classes = Array.isArray(cls)
    ? cls
    : typeof cls === 'string'
      ? cls.split(/\s+/)
      : []
  return classes
    .find(
      (name): name is string =>
        typeof name === 'string' && name.startsWith('language-'),
    )
    ?.slice('language-'.length)
    .toLowerCase()
}

interface MentionSpan {
  index: number
  length: number
  element: Element
}

/* Built-in mentions: `@fn(<id>)`, `#file(<path>)`, `/skill:<id>`. */
function builtinMentionSpans(value: string): MentionSpan[] {
  if (
    !value.includes('@fn(') &&
    !value.includes('#file(') &&
    !value.includes(SKILL_PREFIX)
  ) {
    return []
  }
  const spans: MentionSpan[] = []
  /* matchAll iterates with stateless semantics on a /g regex, so we don't
 have to babysit MENTION_RE.lastIndex between calls. */
  for (const m of value.matchAll(MENTION_RE)) {
    /* Group 1 = `@fn` id, group 2 = `#file` path, group 3 = skill id (the
 alternation makes exactly one of them defined per match). */
    const className =
      m[1] !== undefined
        ? 'fn-mention'
        : m[2] !== undefined
          ? 'file-mention'
          : 'skill-mention'
    spans.push({
      index: m.index ?? 0,
      length: m[0].length,
      element: {
        type: 'element',
        tagName: 'span',
        properties: { className: [className] },
        children: [{ type: 'text', value: m[1] ?? m[2] ?? m[3] }],
      },
    })
  }
  return spans
}

/* Worker-defined mentions: `@<provider>(id="<id>")`. Markdown has already
 applied its backslash escapes by now, so an id holding a quote or a
 backslash (never the case for the uuids and keys providers use) does not
 render as a pill here; the composer and the agent read the raw text. */
function workerMentionSpans(value: string): MentionSpan[] {
  return findMentions(value).map((m) => ({
    index: m.index,
    length: m.token.length,
    element: {
      type: 'element',
      tagName: 'span',
      properties: {
        className: ['worker-mention'],
        dataMentionName: m.name,
        dataMentionId: m.id,
      },
      children: [{ type: 'text', value: m.token }],
    },
  }))
}

function splitMention(value: string): Array<Text | Element> {
  const spans = [...builtinMentionSpans(value), ...workerMentionSpans(value)]
  if (spans.length === 0) return []
  spans.sort((a, b) => a.index - b.index)
  const out: Array<Text | Element> = []
  let last = 0
  for (const span of spans) {
    // Overlapping matches cannot both be pills; the earlier one wins.
    if (span.index < last) continue
    if (span.index > last) {
      out.push({ type: 'text', value: value.slice(last, span.index) })
    }
    out.push(span.element)
    last = span.index + span.length
  }
  if (last < value.length) {
    out.push({ type: 'text', value: value.slice(last) })
  }
  return out
}

const linkClassName = 'chat-prose-link'

/**
 * Open a validated local reference and announce recoverable failures beside
 * its label. `look` is what the button wears: a prose `link`, an
 * `inline-file` code chip, or a file `mention` pill.
 */
function FileReferenceButton({
  reference,
  problem,
  look,
  className,
  children,
  title,
}: {
  reference?: FileMentionRef | null
  problem?: string | null
  look: 'link' | 'inline-file' | 'mention' | 'code-head'
  className?: string
  children: ReactNode
  title: string
}) {
  const openFile = useOpenMessageFile()
  const [error, setError] = useState<string | null>(null)
  const id = useId()
  return (
    <>
      <Pressable
        className={cn(
          look === 'link' &&
            'chat-prose-link cursor-pointer text-left break-words focus-visible:ring-3 focus-visible:outline-none focus-visible:outline-ring',
          look === 'inline-file' && 'chat-inline-file-button',
          look === 'code-head' &&
            'min-w-0 cursor-pointer text-left hover:text-ink',
          look === 'mention' &&
            'inline cursor-pointer rounded-xs focus-visible:ring-3 focus-visible:outline-none focus-visible:outline-ring',
          className,
        )}
        title={title}
        aria-describedby={error ? id : undefined}
        onClick={async () => {
          setError(null)
          try {
            if (problem) throw new Error(problem)
            if (reference) await openFile?.(reference)
          } catch (cause) {
            setError(
              cause instanceof Error
                ? cause.message
                : 'Could not open this file. Try again.',
            )
          }
        }}
      >
        {children}
      </Pressable>
      {error ? (
        <span
          id={id}
          role="alert"
          className="ml-2 break-words text-xs text-alert"
        >
          {error}
        </span>
      ) : null}
    </>
  )
}

/**
 * Open an `iii://storage/…` reference (the Storage page at the object, see
 * lib/storage-link) and say beside it why it could not, like a file
 * reference. The click opens it directly: a new tab, when one is needed,
 * must open within the click.
 */
function StorageLinkButton({
  link,
  look,
  className,
  children,
}: {
  link: StorageLink
  look: 'link' | 'inline-file'
  className?: string
  children: ReactNode
}) {
  const [error, setError] = useState<string | null>(null)
  const id = useId()
  return (
    <>
      <Pressable
        className={cn(
          look === 'link' &&
            'chat-prose-link cursor-pointer text-left break-words focus-visible:ring-3 focus-visible:outline-none focus-visible:outline-ring',
          look === 'inline-file' && 'chat-inline-file-button',
          className,
        )}
        title={`open ${storageLinkLabel(link)} in Storage`}
        aria-describedby={error ? id : undefined}
        onClick={(event) => {
          // A link around it opens nothing more (one tab, one page).
          event.stopPropagation()
          setError(null)
          openStorageLink(link).catch((cause: unknown) => {
            setError(
              cause instanceof Error
                ? cause.message
                : 'Could not open this storage link. Try again.',
            )
          })
        }}
      >
        <InsideStorageLink.Provider value={true}>
          {children}
        </InsideStorageLink.Provider>
      </Pressable>
      {error ? (
        <span
          id={id}
          role="alert"
          className="ml-2 break-words text-xs text-alert"
        >
          {error}
        </span>
      ) : null}
    </>
  )
}

/** Inside a storage link's button: inline code in its label stays code, so
    `[`iii://storage/…`](iii://storage/…)` is one button, not two nested. */
const InsideStorageLink = createContext(false)

/** Inline code that is exactly one storage reference (no spaces around or in it). */
const STORAGE_TOKEN_RE = /^iii:\/\/storage\/\S+$/i

/** Where a held picture inside a link puts its button: after the link, since
    a button can't sit in a link or in another button. Undefined outside a
    link; null until the place is mounted. */
const PictureButtonSlot = createContext<HTMLElement | null | undefined>(
  undefined,
)

function hasPicture(node: Element | undefined): boolean {
  return !!node?.children.some(
    (child) =>
      child.type === 'element' &&
      (child.tagName === 'img' || hasPicture(child)),
  )
}

function MarkdownLink({
  node,
  ...link
}: ComponentPropsWithoutRef<'a'> & { node?: Element }) {
  const [slot, setSlot] = useState<HTMLElement | null>(null)
  if (!hasPicture(node)) return <LinkTarget {...link} />
  return (
    <>
      <PictureButtonSlot.Provider value={slot}>
        <LinkTarget {...link} />
      </PictureButtonSlot.Provider>
      <span ref={setSlot} />
    </>
  )
}

/** A footnote, its way back, or a heading: a place in this text, not a page. */
function goToPlaceInText(event: MouseEvent<HTMLAnchorElement>) {
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
  event.preventDefault()
  const link = event.currentTarget
  const target = fragmentTarget(link, link.getAttribute('href') ?? '')
  if (!target) return
  // The keyboard and a screen reader go on from there too.
  if (target.tabIndex < 0) target.tabIndex = -1
  target.focus({ preventScroll: true })
  target.scrollIntoView({ block: 'center' })
}

/** Whether a link's words are its file's own name or path. */
function namesFile(children: ReactNode, { path }: FileMentionRef): boolean {
  const only =
    Array.isArray(children) && children.length === 1 ? children[0] : children
  if (typeof only !== 'string') return false
  const name = only.replace(LINES, '').replace(/^\.?\//, '')
  return name !== '' && `/${path}`.endsWith(`/${name}`)
}

/** Route local file destinations to the originating chat's IDE and storage
    references to Storage; preserve ordinary web links. */
function LinkTarget({
  href,
  className,
  children,
  title,
  ...rest
}: ComponentPropsWithoutRef<'a'>) {
  const openFile = useOpenMessageFile()
  // An empty address, or one the console doesn't open (`obsidian://…`, see
  // `urlTransform`): as a link it would open this page a second time.
  if (!href) return <span className={className}>{children}</span>
  const storage = parseStorageLink(href)
  if (storage) {
    return (
      <StorageLinkButton link={storage} look="link" className={className}>
        {children}
      </StorageLinkButton>
    )
  }
  const ref = parseMarkdownFileLink(href)
  const problem = markdownFileLinkError(href)
  if (openFile && (ref || problem)) {
    return (
      <FileReferenceButton
        reference={ref}
        problem={problem}
        look="link"
        className={className}
        title={
          ref
            ? `open ${ref.path}${ref.range ? `:${ref.range.from}-${ref.range.to}` : ''} in the IDE (current file on disk)`
            : (problem ?? '')
        }
      >
        {ref && namesFile(children, ref) ? (
          <ContextChip kind="file" dir="ltr">
            <PathMark path={ref.path} />
            <ContextChipLabel>{children}</ContextChipLabel>
          </ContextChip>
        ) : (
          children
        )}
      </FileReferenceButton>
    )
  }
  if (href?.startsWith('#')) {
    return (
      <a
        href={href}
        className={cn(linkClassName, className)}
        title={title}
        {...rest}
        onClick={goToPlaceInText}
      >
        {children}
      </a>
    )
  }
  return (
    <a
      href={href}
      className={cn(linkClassName, className)}
      title={title}
      target="_blank"
      rel="noopener noreferrer"
    >
      {Children.toArray(children).some((part) => typeof part === 'string') ? (
        <span aria-hidden className="chat-link-mark text-ink-faint">
          <Globe className="size-4" />
        </span>
      ) : null}
      {children}
    </a>
  )
}

const NOTES = {
  note: { label: 'Note', Icon: Info, color: 'text-accent-ink' },
  tip: { label: 'Tip', Icon: Sparkles, color: 'text-ok-strong' },
  important: { label: 'Important', Icon: Flag, color: 'text-skill' },
  warning: { label: 'Warning', Icon: TriangleAlert, color: 'text-warn-strong' },
  caution: { label: 'Caution', Icon: CircleAlert, color: 'text-alert-strong' },
}

/** One of GitHub's notes: its name in colour, then its text as any other. */
function Note({ kind, children }: { kind: NoteKind; children: ReactNode }) {
  const { label, Icon, color } = NOTES[kind]
  return (
    <div role="note" data-markdown-note={kind} className="relative my-3 pl-4">
      <span
        aria-hidden
        className={cn('absolute inset-y-0 left-0 w-0.5 bg-current', color)}
      />
      <p
        data-markdown-note-title=""
        className={cn(
          'mb-1 flex items-center gap-1.5 text-sm font-medium',
          color,
        )}
      >
        <Icon aria-hidden className="size-4 shrink-0" />
        {label}
      </p>
      {children}
    </div>
  )
}

const INLINE_CODE_CLASS =
  'font-code text-xs rounded-md border border-border bg-paper-2 text-ink px-1 py-0.5'

/**
 * Inline code that is more than code: a bare web address becomes a link
 * that opens in a new tab; an `iii://storage/…` reference opens in Storage;
 * a file name gets its language mark, and opens in the IDE when the chat has
 * one (like a markdown file link).
 */
function InlineCode({
  text,
  className,
  children,
  rest,
}: {
  text: string | null
  className?: string
  children: ReactNode
  rest: ComponentPropsWithoutRef<'code'>
}) {
  const openFile = useOpenMessageFile()
  const insideStorageLink = useContext(InsideStorageLink)
  const storage =
    text !== null && !insideStorageLink && STORAGE_TOKEN_RE.test(text)
      ? parseStorageLink(text)
      : null
  if (storage) {
    return (
      <StorageLinkButton link={storage} look="inline-file">
        <code className={cn(INLINE_CODE_CLASS, className)} {...rest}>
          {children}
        </code>
      </StorageLinkButton>
    )
  }
  const kind = text === null ? { kind: 'code' as const } : inlineCodeKind(text)
  if (kind.kind === 'url') {
    return (
      <a
        href={kind.href}
        target="_blank"
        rel="noopener noreferrer"
        title={`open ${kind.href}`}
        className="chat-inline-code-link"
      >
        <code className={cn(INLINE_CODE_CLASS, className)} {...rest}>
          {children}
        </code>
      </a>
    )
  }
  if (kind.kind === 'file') {
    const ref = text ? parseMarkdownFileLink(text) : null
    const chip = (
      <ContextChip
        kind="file"
        className={className}
        onDoubleClick={rest.onDoubleClick}
        title={openFile && ref ? undefined : (text ?? undefined)}
      >
        <InlineFileMark icon={kind.icon} />
        {text === null ? (
          <ContextChipLabel>{children}</ContextChipLabel>
        ) : (
          <FileName path={text} />
        )}
      </ContextChip>
    )
    if (openFile && ref) {
      return (
        <FileReferenceButton
          reference={ref}
          look="inline-file"
          title={`open ${ref.path} in the IDE (current file on disk)`}
        >
          {chip}
        </FileReferenceButton>
      )
    }
    return chip
  }
  return (
    <code className={cn(INLINE_CODE_CLASS, className)} {...rest}>
      {children}
    </code>
  )
}

/** A browser marks one word, and ends at a dot, a space or a hyphen: a command
    or a branch is wanted whole. In a link or a button a click does its own. */
function markAll(event: MouseEvent<HTMLElement>) {
  if (event.currentTarget.closest('a, button')) return
  document.getSelection()?.selectAllChildren(event.currentTarget)
}

/** The values above a skill or a prompt are for a program; drawn, they'd be a
    line and a heading. */
const withoutFrontmatter = (source: string) =>
  source.replace(/^---\r?\n(?=[\w-]+[ \t]*:)[\s\S]*?\n---[ \t]*(?:\r?\n|$)/, '')

/** A README, a prompt or a pull request's text that a reply hands over: its
    source, and an eye that shows it as the finished text once the reply is
    written. */
function MarkdownFence({
  source,
  language,
  title,
}: {
  source: string
  language: string
  title: string | null
}) {
  const streaming = useContext(MermaidStreamingContext)
  return (
    <CodeBlock
      code={source}
      language={language}
      file={title ? <FenceFile title={title} /> : undefined}
      result={
        streaming ? undefined : (
          <Markdown>{withoutFrontmatter(source)}</Markdown>
        )
      }
    />
  )
}

/** The file a code block is from, over the code: a click opens it. */
function FenceFile({ title }: { title: string }) {
  const openFile = useOpenMessageFile()
  const icon = inlineFileIcon(title.replace(LINES, ''))
  const ref = parseMarkdownFileLink(title)
  // Too long for the head: the folders are cut, not the file's own name.
  const base = title.slice(title.lastIndexOf('/') + 1)
  const folders = title.slice(0, title.length - base.length)
  const name = (
    <>
      {icon ? <InlineFileMark icon={icon} /> : null}
      <span className="flex min-w-0">
        <span className="truncate">{folders}</span>
        <span className="shrink-0">{base}</span>
      </span>
    </>
  )
  if (!openFile || !ref) return <span title={title}>{name}</span>
  return (
    <FileReferenceButton
      reference={ref}
      look="code-head"
      title={`open ${title} in the IDE (current file on disk)`}
    >
      {name}
    </FileReferenceButton>
  )
}

/** Make transcript file mentions actionable without turning folder pills into file opens. */
function MarkdownFileMention({ path, range }: FileMentionRef) {
  const openFile = useOpenMessageFile()
  const pill = <FileMentionPill path={path} range={range} />
  if (!openFile || path.endsWith('/')) return pill
  return (
    <FileReferenceButton
      reference={{ path, range }}
      look="mention"
      title={`open ${path} in the IDE (current file on disk)`}
    >
      {pill}
    </FileReferenceButton>
  )
}

/** `/a/b/shot.png` → `shot.png`; a URL keeps its last path segment. */
export function imageFileName(src: string | undefined, alt: string): string {
  if (!src) return alt || 'image'
  const withoutQuery = src.split(/[?#]/)[0]
  const last = withoutQuery.split('/').filter(Boolean).pop()
  try {
    return last ? decodeURIComponent(last) : alt || 'image'
  } catch {
    return last ?? alt ?? 'image'
  }
}

/** A source the browser can fetch on its own; a bare local path cannot be. */
function isFetchableImage(src: string | undefined): boolean {
  return (
    !!src &&
    /^(https?:|data:|blob:|\/[^/]|\.\.?\/|[^/:]+\/)/.test(src) &&
    !/^\/Users\/|^\/home\/|^[A-Za-z]:\\/.test(src)
  )
}

/** Keep the keyboard where the person tapped: the button and the picture
    replace each other. */
function takeFocus(node: HTMLElement | null) {
  if (document.activeElement === document.body) {
    node?.focus({ preventScroll: true })
  }
}

/**
 * An image in a reply. A fetchable source renders inline; anything the
 * browser cannot load (a path on the machine, a missing file) becomes a
 * file chip naming the image, with the picture itself in a hover card
 * when it turns out to load after all. No broken-image glyphs either way.
 *
 * A picture from another origin is held: fetching it would hand its host
 * whatever the text put in the address, so it is a chip that names the host
 * until the person asks for it. The answer is for this address only, and is
 * asked for once the reply is written: until then the address can still grow.
 */
function MarkdownImage({
  src,
  alt,
  title,
}: {
  src?: string
  alt: string
  title?: string
}) {
  const [failed, setFailed] = useState(false)
  const [previewFailed, setPreviewFailed] = useState(false)
  const [asked, setAsked] = useState<string>()
  const [refused, setRefused] = useState<string>()
  const slot = useContext(PictureButtonSlot)
  const writing = useContext(MermaidStreamingContext)
  const name = imageFileName(src, alt)
  const host = src ? remotePictureHost(src) : null
  if (src && host !== null && asked === src) {
    return (
      <InlinePicture
        key={src}
        src={src}
        alt={alt}
        title={title}
        tabIndex={-1}
        ref={takeFocus}
        onBroken={() => {
          setAsked(undefined)
          setRefused(src)
        }}
      />
    )
  }
  if (src && host === null && isFetchableImage(src) && !failed) {
    return (
      <InlinePicture
        key={src}
        src={src}
        alt={alt}
        title={title}
        loading="lazy"
        onBroken={() => setFailed(true)}
      />
    )
  }
  const from =
    host === null
      ? null
      : refused === src
        ? `can't load from ${host}`
        : `from ${host}`
  const chip = (
    // An image that is not drawn inline is still an image to a screen
    // reader: named by its alt text (else its file name).
    <span
      className={cn('chat-prose-image-chip', from && 'flex-wrap')}
      data-image-chip=""
      role="img"
      aria-label={from ? `${alt || name}, ${from}` : alt || name}
      // Its own address when it is held, not what the text calls it.
      title={(from ? src : title) ?? src ?? name}
    >
      <ImageIcon aria-hidden className="size-4 shrink-0 text-ink-faint" />
      <span className="chat-prose-image-chip__name">{name}</span>
      {alt && alt !== name ? (
        <span className="chat-prose-image-chip__alt">{alt}</span>
      ) : null}
      {from ? (
        <span className="chat-prose-image-chip__host">{from}</span>
      ) : null}
    </span>
  )
  if (from) {
    const button = (
      <Button
        variant="secondary"
        size="xs"
        className="ml-1.5 h-auto min-h-control-xs max-w-full whitespace-normal wrap-anywhere align-middle"
        aria-label={`Show picture: ${alt || name}, ${from}`}
        ref={refused === src ? takeFocus : undefined}
        data-find-skip=""
        onClick={(event) => {
          // Through the portal it would reach the link this picture is in.
          event.stopPropagation()
          setAsked(src)
        }}
      >
        {/* After a link, which can hold several, it says which one. */}
        {slot === undefined ? 'Show picture' : `Show picture ${from}`}
      </Button>
    )
    return (
      <>
        {chip}
        {writing
          ? null
          : slot === undefined
            ? button
            : slot && createPortal(button, slot)}
      </>
    )
  }
  if (!src) return chip
  return (
    <PreviewCard.Root>
      <PreviewCard.Trigger
        render={<span />}
        className="chat-prose-image-chip-trigger"
      >
        {chip}
      </PreviewCard.Trigger>
      <PreviewCard.Portal>
        <PreviewCard.Positioner side="top" sideOffset={8} className="z-50">
          <PreviewCard.Popup
            className={cn(
              NEUTRAL_SURFACE,
              'chat-prose-image-preview rounded-lg bg-popover p-1.5 font-inter text-popover-foreground shadow-md ring-1 ring-popover-edge',
            )}
          >
            {previewFailed ? (
              <span className="chat-prose-image-preview__missing">
                <ImageOff aria-hidden className="size-4 shrink-0" />
                No preview for {name}
              </span>
            ) : (
              <img
                className="chat-prose-image-preview__img"
                src={src}
                alt={alt}
                onError={() => setPreviewFailed(true)}
              />
            )}
          </PreviewCard.Popup>
        </PreviewCard.Positioner>
      </PreviewCard.Portal>
    </PreviewCard.Root>
  )
}

/* Chat table cells wrap their text (the shared cells are `whitespace-nowrap`)
   inside a box as wide as the content, up to 32ch. That box is the column's
   floor: short columns stay tight, a long one wraps at a readable width, and
   a table whose floors outgrow the message scrolls instead of squeezing every
   column to a word per line. `break-words` splits a token longer than the box
   (a URL); `inline-block` keeps the cell's GFM alignment. */
const MARKDOWN_CELL_CLASS = 'whitespace-normal'
const MARKDOWN_CELL_CONTENT_CLASS =
  'inline-block w-max max-w-[32ch] align-top break-words'

const components: Components = {
  h1: ({ className, ...rest }) => (
    <h1
      className={cn(
        'chat-prose-h1 font-mono text-lg font-medium tracking-[-0.02em] text-ink mt-6 mb-3 first:mt-0',
        className,
      )}
      {...rest}
    />
  ),
  h2: ({ className, ...rest }) => (
    <h2
      className={cn(
        'chat-prose-h2 font-mono text-base font-semibold tracking-[-0.01em] text-ink mt-6 mb-2 first:mt-0',
        className,
      )}
      {...rest}
    />
  ),
  h3: ({ className, ...rest }) => (
    <h3
      className={cn(
        'chat-prose-h3 font-mono text-sm font-semibold text-ink mt-5 mb-2 first:mt-0',
        className,
      )}
      {...rest}
    />
  ),
  h4: ({ className, ...rest }) => (
    <h4
      className={cn(
        'chat-prose-h4 font-mono text-body font-semibold text-ink-faint mt-4 mb-2 first:mt-0',
        className,
      )}
      {...rest}
    />
  ),
  p: ({ className, ...rest }) => (
    <p
      className={cn(
        'font-mono text-sm leading-[1.7] text-ink my-3 first:mt-0 last:mb-0',
        className,
      )}
      {...rest}
    />
  ),
  ul: ({ className, ...rest }) => (
    <ul
      className={cn(
        'font-mono text-sm leading-[1.7] text-ink my-3 pl-5 list-disc marker:text-ink-faint',
        className,
      )}
      {...rest}
    />
  ),
  ol: ({ className, ...rest }) => (
    <ol
      className={cn(
        'font-mono text-sm leading-[1.7] text-ink my-3 pl-5 list-decimal marker:text-ink-faint tabular-nums',
        className,
      )}
      {...rest}
    />
  ),
  li: ({ className, ...rest }) => (
    <li className={cn('my-1', className)} {...rest} />
  ),
  blockquote: ({ className, node: _, ...rest }) => {
    const kind = (rest as { 'data-note'?: NoteKind })['data-note']
    if (kind) return <Note kind={kind}>{rest.children}</Note>
    return (
      <blockquote
        className={cn(
          'chat-prose-quote border-s-2 border-edge ps-4 my-3',
          className,
        )}
        {...rest}
      />
    )
  },
  hr: ({ className, ...rest }) => (
    <hr
      className={cn('my-6 border-0 border-t border-edge', className)}
      {...rest}
    />
  ),
  a: MarkdownLink,
  img: ({ src, alt, title }) => (
    <MarkdownImage
      src={typeof src === 'string' ? src : undefined}
      alt={typeof alt === 'string' ? alt : ''}
      title={typeof title === 'string' ? title : undefined}
    />
  ),
  strong: ({ className, ...rest }) => (
    <strong className={cn('font-semibold text-ink', className)} {...rest} />
  ),
  em: ({ className, ...rest }) => (
    <em className={cn('italic text-ink', className)} {...rest} />
  ),
  b: ({ children }) => <b className="font-semibold text-ink">{children}</b>,
  mark: ({ children }) => (
    <mark className="rounded-xs bg-find px-0.5 text-find-ink">{children}</mark>
  ),
  kbd: ({ children }) => <Kbd className="select-text">{children}</Kbd>,
  details: ({ open, children }) => (
    <details open={open} className="iii-details my-3 text-sm text-ink">
      {children}
    </details>
  ),
  summary: ({ children }) => (
    <summary className="flex w-fit items-center gap-1.5 rounded-xs font-medium">
      <ChevronRight
        aria-hidden
        className="iii-chev size-4 shrink-0 text-ink-faint"
      />
      <span>{children}</span>
    </summary>
  ),
  code: ({ className, children, ...rest }) => {
    /* react-markdown v9+: inline vs block is distinguished by parent (pre) -
 inline if no surrounding pre is present. We rely on the `pre` renderer
 to drop the wrapper styling on block code, and style inline here. */
    const isBlock = typeof className === 'string' && /language-/.test(className)
    if (isBlock) {
      return (
        <code className={cn('font-code', className)} {...rest}>
          {children}
        </code>
      )
    }
    const text =
      typeof children === 'string'
        ? children
        : Array.isArray(children) &&
            children.every((c) => typeof c === 'string')
          ? children.join('')
          : null
    return (
      <InlineCode
        text={text}
        className={className}
        rest={{ ...rest, onDoubleClick: markAll }}
      >
        {children}
      </InlineCode>
    )
  },
  pre: ({ node, className, children, ...rest }) => {
    // Read the unmodified source from hast, before code/mention rendering.
    const codeChild = node?.children?.[0]
    if (
      codeChild &&
      codeChild.type === 'element' &&
      codeChild.tagName === 'code'
    ) {
      const source = codeChild.children
        .filter((child) => child.type === 'text')
        .map((child) => child.value)
        .join('')
        .replace(/\n$/, '')
      const language = codeLanguage(codeChild)
      if (language === 'mermaid') {
        return <MermaidDiagram source={source} />
      }
      const title = fenceTitle(
        (codeChild.data as { meta?: unknown } | undefined)?.meta,
      )
      if (language === 'md' || language === 'markdown') {
        return (
          <MarkdownFence source={source} language={language} title={title} />
        )
      }
      return (
        <CodeBlock
          code={source}
          language={language || undefined}
          file={title ? <FenceFile title={title} /> : undefined}
        />
      )
    }
    return (
      <pre
        className={cn(
          'rounded-lg border border-border bg-bg overflow-x-auto px-5 py-4 my-4 font-code text-xs leading-[1.55] text-ink',
          className,
        )}
        {...rest}
      >
        {children}
      </pre>
    )
  },
  span: ({ className, children, ...rest }) => {
    const cls = typeof className === 'string' ? className : ''
    const classes = cls.split(/\s+/)
    if (classes.includes(CHIP_MARK_CLASS)) {
      return <PlacedChip index={Number(children)} />
    }
    if (classes.includes('worker-mention')) {
      const data = rest as Record<string, unknown>
      const name = data['data-mention-name']
      const id = data['data-mention-id']
      if (typeof name === 'string' && typeof id === 'string') {
        return (
          <span className="contents" data-find-skip="">
            <WorkerMentionPill name={name} id={id} openOnClick />
          </span>
        )
      }
    }
    if (
      classes.includes('fn-mention') ||
      classes.includes('file-mention') ||
      classes.includes('skill-mention')
    ) {
      const payload =
        typeof children === 'string'
          ? children
          : Array.isArray(children) && typeof children[0] === 'string'
            ? children[0]
            : ''
      const ref = parseFileMentionInner(payload)
      return (
        <span className="contents" data-find-skip="">
          {classes.includes('fn-mention') ? (
            <FunctionMentionPill functionId={payload} />
          ) : classes.includes('skill-mention') ? (
            <SlashCommandPill command={`${SKILL_PREFIX}${payload}`} />
          ) : (
            <MarkdownFileMention path={ref.path} range={ref.range} />
          )}
        </span>
      )
    }
    return (
      <span className={className} {...rest}>
        {children}
      </span>
    )
  },
  /* The card's border and corners sit on the viewport, which stays the
     column's width, so all four edges show while a wide table scrolls under
     them. Inside, the table grows with its content (`inline-block
     min-w-full`) rather than losing its last columns; cells wrap their text
     at a bounded width, so one long column cannot crowd out the others. */
  table: ({ className, ...rest }) => (
    <TableViewport
      variant="framed"
      className="my-4"
      // A keyboard stop: Safari focuses no scroll container on its own.
      tabIndex={0}
    >
      <div
        data-slot="table-frame"
        className="inline-block min-w-full align-top"
      >
        <Table
          density="compact"
          inset
          variant="data"
          className={className}
          {...rest}
        />
      </div>
    </TableViewport>
  ),
  thead: ({ className, ...rest }) => (
    <TableHeader className={className} {...rest} />
  ),
  tbody: ({ className, ...rest }) => (
    <TableBody className={className} {...rest} />
  ),
  tfoot: ({ className, ...rest }) => (
    <TableFooter className={className} {...rest} />
  ),
  tr: ({ className, ...rest }) => <TableRow className={className} {...rest} />,
  th: ({ className, children, ...rest }) => (
    <TableHead className={cn(MARKDOWN_CELL_CLASS, className)} {...rest}>
      <span className={MARKDOWN_CELL_CONTENT_CLASS}>{children}</span>
    </TableHead>
  ),
  td: ({ className, children, ...rest }) => (
    <TableCell className={cn(MARKDOWN_CELL_CLASS, className)} {...rest}>
      <span className={MARKDOWN_CELL_CONTENT_CLASS}>{children}</span>
    </TableCell>
  ),
  caption: ({ className, ref: _ref, ...rest }) => (
    <TableCaption className={className} {...rest} />
  ),
}

/* react-markdown keeps http(s), mailto, irc and xmpp hrefs only. A local
   file reference and an `iii://storage/…` reference the console can open
   keep theirs too; any other scheme is still dropped. */
const urlTransform: UrlTransform = (url, key) =>
  key === 'href' &&
  (parseStorageLink(url) ||
    parseMarkdownFileLink(url) ||
    markdownFileLinkError(url))
    ? url
    : defaultUrlTransform(url)
/**
 * Keep the numbers an ordered list was written with. CommonMark only keeps
 * the first item's number and counts on from it, so "3." then "6." came out
 * as 3 and 4. Each item gets the `value` its source line starts with; the
 * browser shows it and counts on from it, as a numbered list should.
 */
function remarkListValues() {
  return (tree: { children?: unknown[] }, file: { value?: unknown }) => {
    const source = typeof file.value === 'string' ? file.value : ''
    const walk = (node: Record<string, unknown>) => {
      if (
        node.type === 'list' &&
        node.ordered === true &&
        Array.isArray(node.children)
      ) {
        for (const item of node.children as Record<string, unknown>[]) {
          const start = (
            item.position as { start?: { offset?: number } } | undefined
          )?.start?.offset
          if (typeof start !== 'number') continue
          const match = /^\s*(\d{1,9})[.)]/.exec(
            source.slice(start, start + 16),
          )
          if (!match) continue
          const data = (item.data ?? {}) as Record<string, unknown>
          const props = (data.hProperties ?? {}) as Record<string, unknown>
          item.data = {
            ...data,
            hProperties: { ...props, value: Number(match[1]) },
          }
        }
      }
      if (Array.isArray(node.children)) {
        for (const child of node.children)
          walk(child as Record<string, unknown>)
      }
    }
    walk(tree as Record<string, unknown>)
  }
}

const remarkPlugins = [remarkGfm, remarkListValues, remarkNotes]
const rehypePlugins = [
  rehypeTags,
  rehypeHeadingIds,
  rehypeChipMarks,
  rehypeFnMention,
]

/** Parsed replies kept between renders and mounts; the oldest leave first. */
const MAX_CACHED = 400
const parsed = new Map<string, ReactElement>()

/**
 * Parse once per text. Opening a long chat parsed every reply, and every
 * later update to the chat (a streamed token, a status change) parsed them
 * all again; the element tree for a given text never changes, so it is kept
 * and shared. A reply still streaming changes every token and is not kept:
 * `createStreamingMarkdown` reads that one.
 */
export function markdownTree(source: string, keep: boolean): ReactElement {
  const hit = parsed.get(source)
  if (hit) {
    // Refresh its place so the replies in view stay cached.
    parsed.delete(source)
    parsed.set(source, hit)
    return hit
  }
  const tree = renderMarkdownTree({
    children: source,
    urlTransform,
    remarkPlugins,
    rehypePlugins,
    components,
  })
  if (keep) {
    parsed.set(source, tree)
    if (parsed.size > MAX_CACHED) {
      const oldest = parsed.keys().next().value
      if (oldest !== undefined) parsed.delete(oldest)
    }
  }
  return tree
}

/** A message's text as it is read, for `find-text`, without drawing it. */
export function markdownRuns(source: string): string[] {
  let runs: string[] = []
  renderMarkdownTree({
    children: source,
    urlTransform,
    remarkPlugins,
    rehypePlugins: [
      ...rehypePlugins,
      () => (tree: Root) => {
        runs = treeRuns(tree)
      },
    ],
    components,
  })
  return runs
}

interface MarkdownNode {
  type: string
  children?: MarkdownNode[]
  position?: { start: { offset?: number }; end: { offset?: number } }
}

/** `markdownTree` in pieces, with what `createStreamingMarkdown` asks for. */
export function parseMarkdownBlocks(source: string): ParsedMarkdown {
  const blocks: BlockRange[] = []
  let hasDefinition = false
  const visit = (node: MarkdownNode) => {
    if (node.type === 'definition' || node.type === 'footnoteDefinition') {
      hasDefinition = true
    }
    node.children?.forEach(visit)
  }
  const readBlocks = () => (tree: MarkdownNode) => {
    for (const { position } of tree.children ?? []) {
      const start = position?.start.offset
      const end = position?.end.offset
      if (start !== undefined && end !== undefined) blocks.push({ start, end })
    }
    visit(tree)
  }
  const tree = renderMarkdownTree({
    children: source,
    urlTransform,
    remarkPlugins: [...remarkPlugins, readBlocks],
    rehypePlugins,
    components,
  }) as ReactElement<{ children?: ReactNode }>
  const { children } = tree.props
  const nodes = Array.isArray(children) ? children : children ? [children] : []
  return { nodes, blocks, hasDefinition }
}

/** The indexes of the chips `source` draws (see `chip-marks.ts`). */
export function chipsDrawnIn(source: string): Set<number> {
  const drawn = new Set<number>()
  if (!source.includes(OPEN)) return drawn
  const visit = (node: ReactNode): void => {
    if (Array.isArray(node)) {
      node.forEach(visit)
    } else if (
      isValidElement<{ className?: string; children?: ReactNode }>(node)
    ) {
      const { className, children } = node.props
      if (className === CHIP_MARK_CLASS) drawn.add(Number(children))
      else visit(children)
    }
  }
  visit(markdownTree(source, true))
  return drawn
}

/** Render sanitized Markdown, routing local references through the enclosing chat when available. */
export const Markdown = memo(function Markdown({
  children,
  className,
  streaming = false,
}: MarkdownProps) {
  const [readStream] = useState(() =>
    createStreamingMarkdown(parseMarkdownBlocks),
  )
  // Both hold the same keyed blocks, so a reply that finishes keeps the
  // elements it was written into.
  const tree = useMemo(
    () => (streaming ? readStream(children) : markdownTree(children, true)),
    [children, streaming, readStream],
  )
  const shared = useMemo(() => sharedNames(children), [children])
  return (
    <MermaidStreamingContext.Provider value={streaming}>
      <SharedNames.Provider value={shared}>
        <div data-markdown="" className={cn('text-ink', className)}>
          {tree}
        </div>
      </SharedNames.Provider>
    </MermaidStreamingContext.Provider>
  )
})
