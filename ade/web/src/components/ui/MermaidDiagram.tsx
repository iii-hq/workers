import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/ui/Button'
import { ImageViewer } from '@/components/ui/ImageViewer'
import { useTheme } from '@/hooks/use-theme'
import { cachedMermaidSvg, renderMermaid } from '@/lib/mermaid'

export const MermaidStreamingContext = createContext(false)

type DiagramResult = { source: string } & (
  | { url: string; error?: never }
  | { error: true; url?: never }
)

export function MermaidDiagram({ source }: { source: string }) {
  const streaming = useContext(MermaidStreamingContext)
  const [theme] = useTheme()
  const [result, setResult] = useState<DiagramResult | null>(null)
  const [fit, setFit] = useState(true)
  const [expanded, setExpanded] = useState(false)
  const [previewHeight, setPreviewHeight] = useState(320)
  const figureRef = useRef<HTMLElement>(null)
  const viewportRef = useRef<HTMLElement>(null)

  // Layout effects: a cached diagram is in place before the row first paints, so
  // remounting in the transcript's window does not flash or change its height.
  useLayoutEffect(() => {
    // Incomplete fences and syntax are expected during streaming. Do not load
    // the renderer or show parse errors until the assistant finishes its message.
    if (streaming) return
    let active = true
    const show = (svg: string) => {
      if (!active) return
      // SVG as an image is inert: no scripts, event handlers, interactive
      // links or HTML injection into the chat DOM.
      const url = URL.createObjectURL(
        new Blob([svg], { type: 'image/svg+xml' }),
      )
      setResult({ source, url })
    }
    const cached = cachedMermaidSvg(source, theme)
    if (cached !== undefined) show(cached)
    else {
      void renderMermaid(source, theme).then(show, () => {
        if (active) setResult({ source, error: true })
      })
    }
    return () => {
      active = false
    }
  }, [source, theme, streaming])

  // Released once another picture has taken its place, not before: Expand can
  // still load it while the next one is being drawn.
  const shownUrl = result?.url
  useEffect(
    () => () => {
      if (shownUrl) URL.revokeObjectURL(shownUrl)
    },
    [shownUrl],
  )

  // After a theme switch the old picture stays until the new one replaces it:
  // without a picture the row would collapse for a moment.
  const current = !streaming && result?.source === source ? result : null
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
    <pre className="overflow-x-auto p-4 font-code text-[12.5px] leading-[1.55] text-ink">
      <code className="language-mermaid">{source}</code>
    </pre>
  )

  return (
    <figure
      ref={figureRef}
      className="my-4 min-w-0 max-w-full rounded-lg border border-border bg-bg"
      data-mermaid-diagram=""
    >
      <figcaption className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-2 text-xs text-ink-faint">
        <span>Mermaid</span>
        {current?.url ? (
          <div className="flex items-center gap-1">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              aria-label="Fit entire diagram"
              aria-pressed={fit}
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
              onClick={() => setFit(false)}
            >
              100%
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              aria-label="Expand diagram"
              onClick={() => setExpanded(true)}
            >
              Expand
            </Button>
          </div>
        ) : null}
      </figcaption>
      {current?.url ? (
        <>
          <ImageViewer
            open={expanded}
            onOpenChange={setExpanded}
            src={current.url}
            alt="Mermaid diagram"
            title="Mermaid diagram"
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
              alt="Mermaid diagram"
              className="mx-auto block h-auto"
              style={{
                width: 'auto',
                maxWidth: fit ? '100%' : 'none',
                maxHeight: fit ? previewHeight : 'none',
                objectFit: 'contain',
              }}
            />
          </section>
          <details className="border-t border-border">
            <summary className="cursor-pointer px-4 py-2 text-xs text-ink-faint">
              View source
            </summary>
            {sourceBlock}
          </details>
        </>
      ) : (
        <>
          <p className="px-4 pt-3 text-xs text-ink-faint" role="status">
            {streaming
              ? 'Diagram will render when the message is complete.'
              : current?.error
                ? 'Unable to render this diagram. Mermaid source is shown below.'
                : 'Rendering diagram…'}
          </p>
          {sourceBlock}
        </>
      )}
    </figure>
  )
}
