/* A PDF in the browser's own viewer. Where it draws none, a way to open it and
   its text, when a worker that reads PDFs is there. */

import { Button, type Host } from '@iii-dev/console-ui'
import { FileText } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { PaneNotice } from './PaneNotice'
import { type PdfText, readPdfText } from './pdf-text'
import type { PreviewState } from './preview-state'

/** How this browser shows a PDF. Tried in December 2026 with made-up files whose
    scripts ask for addresses, message boxes and printing: no viewer asked for
    an address, but two open boxes by themselves. */
export function pdfWay({ pdfViewerEnabled, userAgent }: Pick<Navigator, 'pdfViewerEnabled' | 'userAgent'>): 'sandboxed' | 'asks' | 'elsewhere' {
  if (pdfViewerEnabled !== true) return 'elsewhere'
  // Firefox 151 draws it in a sandbox, which keeps the boxes and the printing away.
  if (/Gecko\/\d/.test(userAgent)) return 'sandboxed'
  // Chromium 149 draws nothing in any sandbox. Without one, a PDF can open boxes
  // without end, also after a reload: the page runs on, so PreviewGuard sees no
  // standstill. So a person says when.
  if (/Chrom(e|ium)\//.test(userAgent)) return 'asks'
  // WebKit 26.5 leaves the iframe white: the file inherits the console's
  // `frame-ancestors 'none'`. Nobody has looked at any other browser.
  return 'elsewhere'
}

interface PdfPreviewProps {
  host: Host
  url: string
  blob: Blob
  name: string
  state: PreviewState
}

export function PdfPreview(props: PdfPreviewProps) {
  const [asked, setAsked] = useState(false)
  const way = pdfWay(navigator)
  if (way === 'elsewhere') return <PdfElsewhere {...props} />
  if (way === 'asks' && !asked)
    return (
      <PaneNotice
        Icon={FileText}
        title="This PDF waits for a click"
        path={props.name}
        detail="In this browser a PDF can open message boxes by itself."
        actions={
          <Button type="button" variant="ghost" size="sm" onClick={() => setAsked(true)}>
            Show PDF
          </Button>
        }
      />
    )
  // An `<iframe>`: the console's policy keeps `<embed>` and `<object>` out.
  return <iframe className="shui-pdf" title={props.name} sandbox={way === 'sandboxed' ? 'allow-scripts' : undefined} src={props.url} />
}

const MISSING: Record<Exclude<PdfText['kind'], 'text'>, string> = {
  absent: 'Its text can stand here when the pdf or the document worker runs.',
  locked: 'It is locked with a password, so its text is not shown here.',
  empty: 'It has no text to show here. It may be a scan.',
  large: 'It is too large for its text to be read here.',
  failed: 'Its text could not be read.',
}
/** What can be over the next time. */
const canChange = ({ kind }: PdfText) => kind === 'absent' || kind === 'failed'

function PdfElsewhere({ host, url, blob, state }: PdfPreviewProps) {
  // Kept with the tab, and read once, unless another try can end better.
  const kept = (state.model ??= {}) as { reading?: Promise<PdfText>; text?: PdfText }
  const [text, setText] = useState(kept.text)
  const [attempt, setAttempt] = useState(0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` reads again
  useEffect(() => {
    let gone = false
    kept.reading ??= readPdfText(host, blob)
    void kept.reading.then((read) => {
      if (canChange(read)) kept.reading = undefined
      else kept.text = read
      if (!gone) setText(read)
    })
    return () => {
      gone = true
    }
  }, [host, blob, kept, attempt])
  return (
    <div className="shui-pdf-elsewhere">
      <div className="shui-preview-note" role="note">
        This browser does not show a PDF inside the IDE.
        <Button asChild variant="secondary" size="sm">
          <a href={url} target="_blank" rel="noopener">
            Open in a new tab
          </a>
        </Button>
      </div>
      {text === undefined ? (
        <p className="shui-side-note">reading its text…</p>
      ) : text.kind === 'text' ? (
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region has to take the keyboard
        <div className="shui-pdf-text" role="region" aria-label="Text of the PDF" tabIndex={0}>
          <p>{text.cut ? 'The first part of its text, without its layout:' : 'Its text, without its layout:'}</p>
          <pre>{text.text}</pre>
        </div>
      ) : (
        <div className="shui-side-note">
          {MISSING[text.kind]}
          {canChange(text) ? (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => {
                setText(undefined)
                setAttempt((count) => count + 1)
              }}
            >
              Try again
            </Button>
          ) : null}
        </div>
      )}
    </div>
  )
}
