import { ErrorBoundary, Markdown } from '@iii-dev/console-ui'
import { FileWarning } from '@iii-workers/icons'
import type React from 'react'
import { DelimitedPreview } from './DelimitedPreview'
import { RtfPreview } from './document/RtfPreview'
import { ImagePreview } from './image-preview'
import { NotebookPreview } from './NotebookPreview'
import { PreviewNotice } from './PreviewNotice'
import type { PreviewFile } from './preview-state'
import { asImage } from './saved-drawings'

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
  return isDelimitedPath(path) || isNotebookPath(path) || isRtfPath(path)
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
  if (isNotebookPath(lower)) return <NotebookPreview {...file} />
  if (isRtfPath(lower)) return <RtfPreview {...file} />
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
    const src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(asImage(contents))}`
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
    <ErrorBoundary
      fallback={() => (
        <PreviewNotice
          Icon={FileWarning}
          tone="warn"
          title="This preview failed"
          path={file.path}
          detail="Something in the file is more than its preview can show. The text itself is still there."
          onShowSource={file.onShowSource}
        />
      )}
    >
      <Body {...file} />
    </ErrorBoundary>
  )
}
