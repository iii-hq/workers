import { Markdown } from '@iii-dev/console-ui'
import { FileWarning, Workflow } from '@iii-workers/icons'
import type React from 'react'
import { DelimitedPreview } from './DelimitedPreview'
import { RtfPreview } from './document/RtfPreview'
import { isMarkdownPath } from './file-kinds'
import { ImagePreview } from './image-preview'
import { NotebookPreview } from './NotebookPreview'
import { PreviewBoundary } from './PreviewBoundary'
import { PreviewNotice } from './PreviewNotice'
import type { PreviewFile } from './preview-state'
import { asImage } from './saved-drawings'

export function isRichPreviewPath(path: string): boolean {
  const lower = path.toLowerCase()
  return (
    lower.endsWith('.html') ||
    lower.endsWith('.htm') ||
    lower.endsWith('.svg') ||
    isMarkdownPath(lower) ||
    opensAsPreview(lower)
  )
}

/** Files whose text says little to a person: they open as their preview, and
    the source is one click away. */
export function opensAsPreview(path: string): boolean {
  return isDelimitedPath(path) || isMermaidPath(path) || isNotebookPath(path) || isRtfPath(path)
}

function isDelimitedPath(path: string): boolean {
  return /\.(?:csv|tsv)$/i.test(path)
}

function isRtfPath(path: string): boolean {
  return /\.rtf$/i.test(path)
}

function isNotebookPath(path: string): boolean {
  return /\.ipynb$/i.test(path)
}

function isMermaidPath(path: string): boolean {
  return /\.(?:mmd|mermaid)$/i.test(path)
}

/** The console draws no longer text than this, and reading it as Markdown
    first would hold up the page. */
const MAX_DIAGRAM = 50_000

function MermaidPreview({ path, contents, firstLines, onShowSource }: PreviewFile) {
  const notice = { Icon: Workflow, path, onShowSource }
  if (firstLines !== undefined || contents.length > MAX_DIAGRAM) {
    return <PreviewNotice {...notice} title="This diagram is too large to draw" detail="The text itself is still there." />
  }
  if (contents.trim() === '') {
    return <PreviewNotice {...notice} title="This diagram is empty" detail="Write it in the source." />
  }
  return (
    <article className="shui-markdown-preview">
      <Markdown>{mermaidBlock(contents)}</Markdown>
    </article>
  )
}

/** The file as the code block the console draws. The fence is longer than any
    row of backticks in the file, so nothing in it can end the block. */
function mermaidBlock(contents: string): string {
  const longest = Math.max(2, ...Array.from(contents.matchAll(/`+/g), ([row]) => row.length))
  const fence = '`'.repeat(longest + 1)
  return `${fence}mermaid\n${contents}\n${fence}`
}

export function isHtmlPath(path: string): boolean {
  const lower = path.toLowerCase()
  return lower.endsWith('.html') || lower.endsWith('.htm')
}

const SCRIPT_TAG = /<script\b/i
// What a page needs loaded to be drawn whole, not a link it navigates to. The
// frame shows `data:` pictures and fonts, so those don't count. No `i` on the
// last one: `new URL(` in a script is not CSS.
const LINKED = [
  /<(?:link\b[^<>]*\bstylesheet|i?frame|object|embed|video|audio)\b/i,
  /<[a-z][^<>]*\s(?:src|srcset|poster|background)\s*=\s*["']?(?!data:|["'#\s>])/i,
  /<(?:image|use|feimage)\b[^<>]*href\s*=\s*["']?(?!data:|["'#\s>])/i,
  /@import\s*["']/i,
  /\burl\(\s*["']?(?!data:|["'#\s)])/,
]

/** What the HTML preview cannot show of this document, as a sentence, or
    null when it renders whole. The preview is a sandboxed `srcdoc` frame
    with the document of `quietPage`: scripts do not run and nothing is
    loaded, so only inline markup, inline styles and `data:` pictures and
    fonts appear. */
export function htmlPreviewLimits(contents: string): string | null {
  const scripts = SCRIPT_TAG.test(contents)
  const linked = LINKED.some((ref) => ref.test(contents))
  if (scripts && linked) return "Static preview: scripts don't run and linked files don't load, so parts of the page may be missing."
  if (scripts) return "Static preview: scripts don't run, so anything they draw is missing."
  if (linked) return "Static preview: linked files, like stylesheets and images, don't load, nor do video, audio or embedded pages."
  return null
}

/** An HTML file as the preview's frame gets it: the page shows what is in the
    file and loads nothing. The policy does not cover what `<link>` and frames
    open. `<link>` and `<frame>` become `<basefont>`, which does nothing, holds
    nothing and may stand in `<head>`; `<iframe>` becomes `<noembed>`, whose
    content is not drawn either: the rest of the page keeps its structure. A
    byte order mark at the file's start is dropped: after the prefix it would be
    page text and end the head early. */
export function quietPage(contents: string): string {
  return `<!doctype html><meta http-equiv="x-dns-prefetch-control" content="off"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:">${contents.replace(/^\uFEFF/, '').replace(/<(\/?)iframe(?=[\s/>])/gi, '<$1noembed').replace(/<(?:link|frame)(?=[\s/>])/gi, '<basefont')}`
}

export function richPreviewNode(file: PreviewFile): React.ReactNode | null {
  const { path, contents } = file
  const lower = path.toLowerCase()
  if (isDelimitedPath(lower)) return <DelimitedPreview {...file} />
  if (isNotebookPath(lower)) return <NotebookPreview {...file} />
  if (isRtfPath(lower)) return <RtfPreview {...file} />
  if (isMermaidPath(lower)) return <MermaidPreview {...file} />
  if (isHtmlPath(lower)) {
    const limits = htmlPreviewLimits(contents)
    return (
      <div className="shui-html-preview">
        {limits !== null ? (
          <p className="shui-preview-note" role="note">
            {limits}
          </p>
        ) : null}
        <iframe className="shui-rich-preview" title={`preview ${path}`} sandbox="" srcDoc={quietPage(contents)} />
      </div>
    )
  }
  if (lower.endsWith('.svg')) {
    const src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(asImage(contents))}`
    return <ImagePreview src={src} name={path} inline />
  }
  if (isMarkdownPath(lower)) {
    return (
      <article className="shui-markdown-preview">
        <Markdown>{contents}</Markdown>
      </article>
    )
  }
  return null
}

const Body = (file: PreviewFile) => richPreviewNode(file)

/** A file's preview. A file can hold something that breaks its preview, which
    then costs only the preview: never the page around it. */
export function RichPreview(file: PreviewFile) {
  return (
    <PreviewBoundary
      contents={file.contents}
      fallback={
        <PreviewNotice
          Icon={FileWarning}
          tone="warn"
          title="This preview failed"
          path={file.path}
          detail="Something in the file is more than its preview can show. The text itself is still there."
          onShowSource={file.onShowSource}
        />
      }
    >
      <Body {...file} />
    </PreviewBoundary>
  )
}
