import type { Mermaid } from 'mermaid'
import scriptUrl from 'mermaid/dist/mermaid.min.js?url'

/**
 * What a diagram's text can make Mermaid fetch while it draws: a node's
 * `img`, an actor's `icon`, `url()` in a style, a class or `themeCSS`. None
 * of it is in the finished diagram (an SVG shown as an image loads nothing),
 * so nothing but Mermaid's own script and `data:` is let through. The script
 * goes by a nonce: in a `srcdoc` document Firefox takes `'self'` for nobody.
 *
 * No DNS lookups ahead of a click either: Firefox does one for a link in an
 * HTML label, and the page's own header doesn't reach in here. A diagram can't
 * turn HTML labels on in the ADE; this holds if that changes.
 */
const policy = (nonce: string) =>
  `default-src 'none'; script-src 'nonce-${nonce}'; style-src 'unsafe-inline'; img-src data:; font-src data:`

export interface MermaidFrame {
  mermaid: Mermaid
  /** Where Mermaid draws and measures; the policy covers this document only. */
  document: Document
}

let opened: Promise<MermaidFrame> | undefined

/** Mermaid in a hidden document of its own, opened once, whose policy keeps
    a diagram from asking any other host for anything. The canvas worker has a
    small copy (canvas/ui/src/lib/mermaid-frame.ts): change both. */
export function mermaidFrame(): Promise<MermaidFrame> {
  opened ??= open().catch((cause: unknown) => {
    opened = undefined
    throw cause
  })
  return opened
}

function open(): Promise<MermaidFrame> {
  const nonce = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
    byte.toString(16).padStart(2, '0'),
  ).join('')
  const script = document.createElement('script')
  script.setAttribute('nonce', nonce)
  script.src = new URL(scriptUrl, document.baseURI).href
  const frame = document.createElement('iframe')
  frame.srcdoc = `<!doctype html><meta http-equiv="x-dns-prefetch-control" content="off"><meta http-equiv="Content-Security-Policy" content="${policy(nonce)}">${script.outerHTML}`
  frame.setAttribute('aria-hidden', 'true')
  frame.tabIndex = -1
  // Laid out, not `display: none`: the drawing measures its own text.
  frame.className =
    'pointer-events-none invisible fixed top-0 left-0 h-200 w-300 border-0'
  return new Promise((resolve, reject) => {
    frame.onload = () => {
      const inside = frame.contentWindow as
        | (Window & { mermaid?: Mermaid })
        | null
      if (inside?.mermaid) {
        resolve({ mermaid: inside.mermaid, document: inside.document })
        return
      }
      frame.remove()
      reject(new Error('Mermaid did not load.'))
    }
    document.body.append(frame)
  })
}
