'use client'

import { WIDE_AT } from '@iii-dev/native-ui-web'
import { AppWindow, Monitor, Smartphone } from '@iii-workers/icons'
import { type PointerEvent, useEffect, useRef, useState } from 'react'
import { Live } from './live'

const SIZES = [
  { id: 'phone', title: 'Phone', w: 390, h: 720, icon: Smartphone },
  { id: 'tablet', title: 'Tablet', w: 780, h: 720, icon: AppWindow },
  { id: 'computer', title: 'Computer', w: 1180, h: 720, icon: Monitor },
] as const
const MIN = 340

/**
 * One app in a window of any width: pick a device, or pull its edge. The app is told its new width as it would be
 * on a device, and lays itself out again.
 */
export function WindowStage({
  bundle,
  height = 640,
  start = 'tablet',
}: {
  bundle: string
  height?: number
  start?: string
}) {
  const box = useRef<HTMLDivElement>(null)
  const [room, setRoom] = useState(0)
  const [asked, setAsked] = useState<number>(SIZES.find((s) => s.id === start)?.w ?? 780)
  const [pulling, setPulling] = useState<{ x: number; w: number } | null>(null)
  useEffect(() => {
    const el = box.current
    if (!el) return
    const measure = () => setRoom(el.clientWidth)
    measure()
    // On a phone, a computer's window would be too small to read: it starts as a phone's.
    if (el.clientWidth < 600) setAsked(SIZES[0].w)
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  const most = Math.max(MIN, Math.max(...SIZES.map((s) => s.w)))
  const w = Math.min(most, Math.max(MIN, asked))
  // A window wider than the page is drawn smaller, whole.
  const scale = room ? Math.min(1, room / w) : 1
  const pull = (e: PointerEvent) => {
    if (pulling) setAsked(Math.min(most, Math.max(MIN, pulling.w + ((e.clientX - pulling.x) * 2) / scale)))
  }
  return (
    <div className="window-stage">
      <div className="window-tools">
        {/* biome-ignore lint/a11y/useSemanticElements: a row of buttons, not a part of a form */}
        <div className="switcher" role="group" aria-label="Window">
          {SIZES.map((s) => {
            const Icon = s.icon
            return (
              <button key={s.id} type="button" aria-pressed={w === s.w} onClick={() => setAsked(s.w)}>
                <Icon size={18} aria-hidden />
                {s.title}
              </button>
            )
          })}
        </div>
        <p className="window-width">
          <b>{Math.round(w)}</b> wide, {w >= WIDE_AT ? 'a wide window' : 'a compact one'}
        </p>
      </div>
      <div className="window-room" ref={box}>
        <div className="window" data-pulling={pulling ? '' : undefined} style={{ width: w * scale, height }}>
          <Live bundle={bundle} width={w} wide={w >= WIDE_AT} keep />
          <div
            className="window-edge"
            role="slider"
            tabIndex={0}
            aria-label="Width of the window"
            aria-valuemin={MIN}
            aria-valuemax={most}
            aria-valuenow={Math.round(w)}
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId)
              setPulling({ x: e.clientX, w })
            }}
            onPointerMove={pull}
            onPointerUp={() => setPulling(null)}
            onPointerCancel={() => setPulling(null)}
            onKeyDown={(e) => {
              const by = { ArrowRight: 40, ArrowLeft: -40 }[e.key]
              if (!by) return
              e.preventDefault()
              setAsked(Math.min(most, Math.max(MIN, w + by)))
            }}
          />
        </div>
      </div>
    </div>
  )
}
