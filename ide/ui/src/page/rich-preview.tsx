import { Markdown } from '@iii-dev/console-ui'
import type React from 'react'
import { ImagePreview } from './image-preview'

export function isRichPreviewPath(path: string): boolean {
  const lower = path.toLowerCase()
  return (
    lower.endsWith('.html') ||
    lower.endsWith('.htm') ||
    lower.endsWith('.svg') ||
    lower.endsWith('.md') ||
    lower.endsWith('.markdown')
  )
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

export function richPreviewNode(path: string, contents: string): React.ReactNode | null {
  const lower = path.toLowerCase()
  if (isHtmlPath(lower)) {
    const limits = htmlPreviewLimits(contents)
    return (
      <div className="shui-html-preview">
        {limits !== null ? (
          <p className="shui-html-preview-note" role="note">
            {limits}
          </p>
        ) : null}
        <iframe className="shui-rich-preview" title={`preview ${path}`} sandbox="" srcDoc={quietPage(contents)} />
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
