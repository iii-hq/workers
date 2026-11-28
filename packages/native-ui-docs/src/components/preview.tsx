'use client'

import { NativeUiPreview, type WebHost, WIDE_AT } from '@iii-dev/native-ui-web'
import { RotateCcw } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { calls, observers } from '@/lib/fixtures'

export interface PreviewProps {
  id: string
  title: string
  bundle: string
  height: number
  /** Start wide (when the page has the room). */
  wide?: boolean
}

type Mode = 'compact' | 'wide'

/**
 * One live example: the real bundle in a Web Worker, drawn by the web host, in a phone-wide frame (compact)
 * or the whole width (wide), following the site's theme. It starts when it comes near the screen.
 */
export function Preview({ id, title, bundle, height, wide }: PreviewProps) {
  const [mode, setMode] = useState<Mode>(wide ? 'wide' : 'compact')
  const [near, setNear] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  const host = useRef<WebHost | null>(null)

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
    <div className="preview" data-mode={mode} data-example={id}>
      <div className="preview-bar">
        <span className="preview-title">{title}</span>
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
      <div className="preview-stage" ref={box} style={{ height }}>
        <div className="preview-frame">
          {near ? (
            <NativeUiPreview
              src={bundle}
              ns="docs"
              windowClass={mode}
              calls={calls}
              observers={observers}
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
