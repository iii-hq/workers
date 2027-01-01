import { Loader2, Maximize2, TriangleAlert } from '@iii-workers/icons'
import {
  createContext,
  useContext,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/ui/Button'
import { IconButton } from '@/components/ui/IconButton'
import { ImageViewer } from '@/components/ui/ImageViewer'
import { type Theme, useTheme } from '@/hooks/use-theme'
import { cachedMermaidSvg, renderMermaid } from '@/lib/mermaid'

export const MermaidStreamingContext = createContext(false)

/** What a diagram's first keyword calls it, as its caption says it. */
const DIAGRAM_NAMES: [RegExp, string][] = [
  [/^sequenceDiagram/, 'Sequence diagram'],
  [/^stateDiagram/, 'State diagram'],
  [/^classDiagram/, 'Class diagram'],
  [/^erDiagram/, 'Entity diagram'],
  [/^(flowchart|graph)\b/, 'Flowchart'],
  [/^gantt\b/, 'Gantt chart'],
  [/^pie\b/, 'Pie chart'],
  [/^mindmap\b/, 'Mind map'],
  [/^timeline\b/, 'Timeline'],
  [/^gitGraph/, 'Git graph'],
  [/^journey\b/, 'User journey'],
  [/^quadrantChart/, 'Quadrant chart'],
  [/^xychart/, 'Chart'],
]

/** `Sequence diagram` for a source that opens with `sequenceDiagram`, past
 *  its front matter and comments; `Diagram` for a kind not listed. */
export function diagramName(source: string): string {
  const first = source
    .replace(/^\s*---\n[\s\S]*?\n---/, '')
    .split('\n')
    .map((line) => line.trim())
    .find((line) => line && !line.startsWith('%%'))
  return (
    DIAGRAM_NAMES.find(([keyword]) => keyword.test(first ?? ''))?.[1] ??
    'Diagram'
  )
}

type DiagramResult = {
  source: string
  theme: Theme
} & ({ url: string; error?: never } | { error: true; url?: never })

export function MermaidDiagram({ source }: { source: string }) {
  const streaming = useContext(MermaidStreamingContext)
  const [theme] = useTheme()
  const [result, setResult] = useState<DiagramResult | null>(null)
  const [fit, setFit] = useState(true)
  const [expanded, setExpanded] = useState(false)
  const [sourceOpen, setSourceOpen] = useState(false)
  const [previewHeight, setPreviewHeight] = useState(320)
  const figureRef = useRef<HTMLElement>(null)
  const viewportRef = useRef<HTMLElement>(null)

  // Layout effects: a cached diagram is in place before the row first paints, so
  // remounting in the transcript's window does not flash or change its height.
  useLayoutEffect(() => {
    // Incomplete fences and syntax are expected during streaming. Do not load
    // Mermaid or show parse errors until the assistant finishes its message.
    if (streaming) return
    let active = true
    let url: string | undefined
    const show = (svg: string) => {
      if (!active) return
      // SVG as an image is inert: no scripts, event handlers, interactive
      // links or HTML injection into the chat DOM. Do not bind Mermaid events.
      url = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' }))
      setResult({ source, theme, url })
    }
    const cached = cachedMermaidSvg(source, theme)
    if (cached !== undefined) show(cached)
    else {
      void renderMermaid(source, theme).then(show, () => {
        if (active) setResult({ source, theme, error: true })
      })
    }
    return () => {
      active = false
      if (url) URL.revokeObjectURL(url)
    }
  }, [source, theme, streaming])

  const current =
    !streaming && result?.source === source && result.theme === theme
      ? result
      : null
  useLayoutEffect(() => {
    if (!current?.url) return
    const figure = figureRef.current
    const viewport = viewportRef.current
    if (!figure || !viewport) return
    const transcript = figure.closest<HTMLElement>('[data-message-list]')
    const px = (value: string) => Number.parseFloat(value) || 0
    const measure = () => {
      const figureStyle = getComputedStyle(figure)
      const viewportStyle = getComputedStyle(viewport)
      const listStyle = transcript ? getComputedStyle(transcript) : null
      const available = transcript
        ? transcript.clientHeight -
          px(listStyle?.paddingTop ?? '') -
          px(listStyle?.paddingBottom ?? '')
        : window.innerHeight * 0.75
      const chrome = figure.offsetHeight - viewport.clientHeight
      const padding =
        px(viewportStyle.paddingTop) + px(viewportStyle.paddingBottom)
      const margin = px(figureStyle.marginTop) + px(figureStyle.marginBottom)
      // Fit BOTH axes, not just the width. A tall flowchart must not extend
      // beyond the transcript viewport underneath the composer.
      setPreviewHeight(
        Math.max(1, Math.min(560, available - chrome - padding - margin)),
      )
    }
    measure()
    const observer =
      typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure)
    if (transcript) observer?.observe(transcript)
    observer?.observe(figure)
    window.addEventListener('resize', measure)
    return () => {
      observer?.disconnect()
      window.removeEventListener('resize', measure)
    }
  }, [current?.url])

  const sourceBlock = (
    <pre className="overflow-x-auto overscroll-x-contain px-3.5 py-3 font-code text-body leading-[1.6] text-ink">
      <code className="language-mermaid">{source}</code>
    </pre>
  )
  const name = diagramName(source)
  const failed = !streaming && current?.error === true

  return (
    <figure
      ref={figureRef}
      className="@container my-3 min-w-0 max-w-full rounded-lg border border-edge bg-card"
      data-mermaid-diagram=""
    >
      <figcaption className="flex min-h-control-lg items-center border-b border-edge pr-1 pl-3.5 font-sans text-body font-medium text-ink-faint pointer-coarse:min-h-control-touch">
        <span className="min-w-0 flex-1 truncate">{name}</span>
        {current?.url ? (
          <>
            {/* On a narrow pane the diagram is always fitted; Expand has
                the zoom. */}
            <span className="hidden items-center @md:flex">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                aria-label="Fit entire diagram"
                aria-pressed={fit}
                className="pointer-coarse:h-control-touch"
                onClick={() => {
                  setFit(true)
                  viewportRef.current?.scrollTo?.({ left: 0, top: 0 })
                }}
              >
                Fit
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                aria-label="Show diagram at actual size"
                aria-pressed={!fit}
                className="pointer-coarse:h-control-touch"
                onClick={() => setFit(false)}
              >
                100%
              </Button>
            </span>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              aria-label="View source"
              aria-expanded={sourceOpen}
              className="pointer-coarse:h-control-touch"
              onClick={() => setSourceOpen((open) => !open)}
            >
              Source
            </Button>
            <IconButton
              label="Expand diagram"
              className="pointer-coarse:size-control-touch"
              onClick={() => setExpanded(true)}
            >
              <Maximize2 aria-hidden />
            </IconButton>
          </>
        ) : null}
      </figcaption>
      {current?.url ? (
        <>
          <ImageViewer
            open={expanded}
            onOpenChange={setExpanded}
            src={current.url}
            alt={name}
            title={name}
          />
          <section
            ref={viewportRef}
            style={{ maxHeight: previewHeight + 32 }}
            className="max-w-full overflow-auto p-4 focus-visible:outline focus-visible:ring-3 focus-visible:outline-none focus-visible:outline-ring"
            aria-label="Mermaid diagram viewport"
            // biome-ignore lint/a11y/noNoninteractiveTabindex: Keyboard users must be able to scroll wide diagrams.
            tabIndex={0}
          >
            <img
              src={current.url}
              alt={name}
              className="mx-auto block h-auto"
              style={{
                width: 'auto',
                maxWidth: fit ? '100%' : 'none',
                maxHeight: fit ? previewHeight : 'none',
                objectFit: 'contain',
              }}
            />
          </section>
          {sourceOpen ? (
            <div className="border-t border-edge">{sourceBlock}</div>
          ) : null}
        </>
      ) : (
        <>
          <p
            className="flex gap-2.5 px-3.5 pt-3 font-sans text-sm text-ink-faint"
            role="status"
          >
            {failed ? (
              <TriangleAlert
                aria-hidden
                className="mt-0.5 size-4 shrink-0 text-warn"
              />
            ) : (
              <Loader2
                aria-hidden
                className="mt-0.5 size-4 shrink-0 animate-spin motion-reduce:animate-none"
              />
            )}
            <span className="min-w-0">
              {streaming
                ? 'Diagram will render when the message is complete.'
                : failed
                  ? 'Unable to render this diagram. Mermaid source is shown below.'
                  : 'Rendering diagram…'}
            </span>
          </p>
          {sourceBlock}
        </>
      )}
    </figure>
  )
}
