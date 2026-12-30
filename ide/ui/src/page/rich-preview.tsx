import { Markdown } from '@iii-dev/console-ui'
import { FileWarning, Workflow } from '@iii-workers/icons'
import type React from 'react'
import { DelimitedPreview } from './DelimitedPreview'
import { ImagePreview } from './image-preview'
import { PreviewBoundary } from './PreviewBoundary'
import { PreviewNotice } from './PreviewNotice'
import type { PreviewFile } from './preview-state'

export function isRichPreviewPath(path: string): boolean {
  const lower = path.toLowerCase()
  return (
    lower.endsWith('.html') ||
    lower.endsWith('.htm') ||
    lower.endsWith('.svg') ||
    lower.endsWith('.md') ||
    lower.endsWith('.markdown') ||
    opensAsPreview(lower)
  )
}

/** Files whose text says little to a person: they open as their preview, and
    the source is one click away. */
export function opensAsPreview(path: string): boolean {
  return isDelimitedPath(path) || isMermaidPath(path)
}

function isDelimitedPath(path: string): boolean {
  return /\.(?:csv|tsv)$/i.test(path)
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
// A resource the page pulls in (not a link it navigates to), by its URL.
const RESOURCE_REF = /<(?:script|link|img|source|video|audio|iframe|embed)\b[^>]*?\b(?:src|href)\s*=\s*["']?([^"'\s>]+)/gi
const REMOTE_REF = /^(?:[a-z][a-z0-9+.-]*:|\/\/|#)/i

/** What the HTML preview cannot show of this document, as a sentence, or
    null when it renders whole. The preview is a sandboxed `srcdoc` frame:
    scripts do not run, and a relative or root path has no folder to
    resolve against, so only inline markup, inline styles and remote
    resources appear. */
export function htmlPreviewLimits(contents: string): string | null {
  const scripts = SCRIPT_TAG.test(contents)
  let local = false
  for (const match of contents.matchAll(RESOURCE_REF)) {
    if (!REMOTE_REF.test(match[1] ?? '')) {
      local = true
      break
    }
  }
  if (scripts && local) return "Static preview: scripts don't run and linked local files don't load, so parts of the page may be missing."
  if (scripts) return "Static preview: scripts don't run, so anything they draw is missing."
  if (local) return "Static preview: linked local files, like stylesheets and images, don't load."
  return null
}

export function richPreviewNode(file: PreviewFile): React.ReactNode | null {
  const { path, contents } = file
  const lower = path.toLowerCase()
  if (isDelimitedPath(lower)) return <DelimitedPreview {...file} />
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
        <iframe className="shui-rich-preview" title={`preview ${path}`} sandbox="" srcDoc={contents} />
      </div>
    )
  }
  if (lower.endsWith('.svg')) {
    const src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(contents)}`
    return <ImagePreview src={src} name={path} inline />
  }
  if (lower.endsWith('.md') || lower.endsWith('.markdown')) {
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
