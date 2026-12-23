/**
 * A finished Mermaid diagram as a picture. The page shows it in an `<img>`,
 * so nothing in it is part of the page.
 *
 * It draws itself in, stroke by stroke with the text fading up after, by
 * animations written into the SVG: they end at the diagram's own look, so a
 * dotted edge gets its own dashes back. Shared by the page preview and the
 * chat cards.
 */

const MAX_ANIMATED_PATHS = 400
const STROKE_MS = 420
const STAGGER_MS = 14
const MAX_DELAY_MS = 900

const KEYFRAMES =
  '@keyframes cv-stroke{from{stroke-dasharray:var(--cv-length);stroke-dashoffset:var(--cv-length)}' +
  'to{stroke-dasharray:var(--cv-length);stroke-dashoffset:0}}@keyframes cv-fade{from{opacity:0}}'

/** What XML can't hold and a diagram's text may: a control character, half an
    emoji (Mermaid shortens a name wherever it stops fitting). */
const NOT_XML = /[^\t\n\r\x20-\ud7ff\ue000-\ufffd\u{10000}-\u{10ffff}]/gu

/** Mermaid's output as a standalone SVG with a size of its own. An export has
    no drawing in: `animated` false. */
export function displaySvg(output: string, animated = true): string {
  // Read as HTML, which Mermaid's labels may be; written back as XML.
  const svg = new DOMParser().parseFromString(output, 'text/html').querySelector('svg')
  const box = (svg?.getAttribute('viewBox') ?? '')
    .trim()
    .split(/[\s,]+/)
    .map(Number)
  if (!svg || box.length !== 4 || !(box[2] > 0 && box[3] > 0)) {
    throw new Error('the diagram has no measurable size')
  }
  svg.setAttribute('width', String(box[2]))
  svg.setAttribute('height', String(box[3]))
  svg.style.removeProperty('max-width')
  if (animated && !window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
    drawIn(svg)
  }
  return new XMLSerializer().serializeToString(svg).replace(NOT_XML, '')
}

function drawIn(svg: SVGSVGElement): void {
  const paths = svg.querySelectorAll('path')
  for (const [i, path] of [...paths].slice(0, MAX_ANIMATED_PATHS).entries()) {
    // An edge the diagram itself animates keeps its own animation.
    if (/edge-animation/.test(path.getAttribute('class') ?? '')) continue
    let length = 0
    try {
      length = path.getTotalLength()
    } catch {
      continue
    }
    if (!Number.isFinite(length) || length <= 0) continue
    const delay = Math.min(i * STAGGER_MS, MAX_DELAY_MS)
    path.style.setProperty('--cv-length', String(length))
    path.style.animation = `cv-stroke ${STROKE_MS}ms ease ${delay}ms backwards`
  }
  const labels = svg.querySelectorAll<SVGElement>('text, foreignObject, image')
  for (const [i, label] of labels.entries()) {
    const delay = Math.min(160 + i * 10, MAX_DELAY_MS)
    label.style.animation = `cv-fade 260ms ease ${delay}ms backwards`
  }
  const style = svg.ownerDocument.createElementNS(svg.namespaceURI, 'style')
  style.textContent = KEYFRAMES
  svg.append(style)
}

/** The address an `<img>` shows a standalone SVG from. Takes any text: it runs
    while a page renders, and half an emoji would throw there. */
export function svgUrl(svg: string): string {
  return `data:image/svg+xml,${encodeURIComponent(svg.replace(NOT_XML, ''))}`
}

/** What a screen reader says of the picture: the diagram's own title and
    description (`accTitle`, `accDescr`), else its kind. */
export function svgName(svg: string): string {
  const root = new DOMParser().parseFromString(svg, 'image/svg+xml').documentElement
  const own = (tag: string) => root.querySelector(`:scope > ${tag}`)?.textContent?.trim()
  // `flowchart-v2`, `stateDiagram`, `quadrantChart`
  const kind = root.getAttribute('aria-roledescription') ?? ''
  const title =
    own('title') || `${kind.replace(/(Diagram|Chart)?(-v\d+)?$/, '')} diagram`.trim()
  return [title, own('desc')].filter(Boolean).join('. ')
}
