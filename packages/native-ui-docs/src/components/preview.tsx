'use client'

import { NativeUiPreview, type WebHost, WIDE_AT, WIDGET_BOX, type WidgetSize } from '@iii-dev/native-ui-web'
import { RotateCcw } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { calls, observers } from '@/lib/fixtures'

export interface PreviewProps {
  id: string
  title: string
  bundle: string
  height: number
  /** Start wide (when the page has the room). */
  wide?: boolean
  /** A Home widget of the app, drawn in a cell at one of its sizes instead of a page. */
  widget?: { id: string; sizes: WidgetSize[] }
}

type Mode = 'compact' | 'wide'

/** The room the stage keeps around a widget's cell. */
const CELL_MARGIN = 32

/**
 * One live example: the real bundle in a Web Worker, drawn by the web host, in a phone-wide frame (compact)
 * or the whole width (wide), following the site's theme; a widget example draws the widget in a Home cell
 * at the size picked. It starts when it comes near the screen.
 */
export function Preview({ id, title, bundle, height, wide, widget }: PreviewProps) {
  const [mode, setMode] = useState<Mode>(wide ? 'wide' : 'compact')
  const [size, setSize] = useState<WidgetSize>(() =>
    widget && !widget.sizes.includes('M') ? (widget.sizes[0] ?? 'M') : 'M',
  )
  const [near, setNear] = useState(false)
  const [stageWidth, setStageWidth] = useState(0)
  const box = useRef<HTMLDivElement>(null)
  const host = useRef<WebHost | null>(null)

  // A widget's cell is no wider than the stage (an XL on a phone).
  useEffect(() => {
    const el = box.current
    if (!widget || !el) return
    const update = () => setStageWidth(el.clientWidth)
    update()
    if (typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(update)
    ro.observe(el)
    return () => ro.disconnect()
  }, [widget])
  const cell = WIDGET_BOX[size]
  const cellWidth = stageWidth ? Math.min(cell.w, stageWidth - CELL_MARGIN) : cell.w

  // A wide example opens compact where the page has no room for a wide window (a phone).
  useEffect(() => {
    if (wide && (box.current?.clientWidth ?? 0) < WIDE_AT) setMode('compact')
  }, [wide])

  useEffect(() => {
    const el = box.current
    if (!el || near) return
    if (typeof IntersectionObserver === 'undefined') {
      setNear(true)
      return
    }
    const io = new IntersectionObserver((entries) => entries.some((e) => e.isIntersecting) && setNear(true), {
      rootMargin: '400px 0px',
    })
    io.observe(el)
    return () => io.disconnect()
  }, [near])

  return (
    <div className="preview" data-mode={widget ? 'widget' : mode} data-example={id}>
      <div className="preview-bar">
        <span className="preview-title">{title}</span>
        {widget ? (
          <fieldset className="preview-modes">
            <legend className="sr-only">Widget size</legend>
            {widget.sizes.map((s) => (
              <button
                key={s}
                type="button"
                aria-pressed={size === s}
                className="preview-mode"
                onClick={() => setSize(s)}
                title={`The ${s} cell: ${WIDGET_BOX[s].w} × ${WIDGET_BOX[s].h} px`}
              >
                {s}
              </button>
            ))}
          </fieldset>
        ) : (
          <fieldset className="preview-modes">
            <legend className="sr-only">Window class</legend>
            {(['compact', 'wide'] as const).map((m) => (
              <button
                key={m}
                type="button"
                aria-pressed={mode === m}
                className="preview-mode"
                onClick={() => setMode(m)}
                title={m === 'compact' ? 'A phone-wide window (compact)' : 'A wide window (720 px and up)'}
              >
                {m === 'compact' ? 'Compact' : 'Wide'}
              </button>
            ))}
          </fieldset>
        )}
        <button
          type="button"
          className="preview-icon"
          aria-label={`Restart the ${title} example`}
          title="Restart"
          onClick={() => host.current?.restart()}
        >
          <RotateCcw size={14} aria-hidden />
        </button>
      </div>
      <div className="preview-stage ph-no-capture" ref={box} style={{ height }}>
        <div className="preview-frame">
          {near ? (
            <NativeUiPreview
              src={bundle}
              ns="docs"
              windowClass={widget ? 'compact' : mode}
              widget={widget ? { id: widget.id, size, w: cellWidth, h: cell.h } : undefined}
              calls={calls}
              observers={observers}
              hostOptions={{ ownPages: true }}
              onHost={(h) => {
                host.current = h
              }}
              style={{ height: '100%' }}
            />
          ) : (
            <div className="preview-placeholder" aria-hidden />
          )}
        </div>
      </div>
    </div>
  )
}
