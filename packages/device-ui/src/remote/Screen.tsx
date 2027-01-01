import { Button } from '@iii-dev/console-ui'
import { type RefObject, useEffect, useRef } from 'react'
import type { Phase } from './api'
import type { Picture } from './video'

/** Keys sent by name. */
const NAMED: Record<string, string> = {
  Enter: 'enter',
  Tab: 'tab',
  Escape: 'escape',
  Backspace: 'backspace',
  Delete: 'delete',
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
}
const WHEEL_IDLE_MS = 140

interface ScreenProps {
  canvas: RefObject<HTMLCanvasElement | null>
  picture: Picture
  size: { width: number; height: number } | null
  onTouch: (phase: Phase, x: number, y: number) => void
  onText: (text: string) => void
  onKeys: (keys: string[]) => void
  onAgain: () => void
}

type Point = { x: number; y: number }
const inside = (v: number) => Math.min(1, Math.max(0, v))

/**
 * The device's screen. One finger: a drag touches, the wheel scrolls. While it
 * has the focus, typing and pasting go to the device; Shift+Escape leaves.
 */
export function Screen({ canvas, picture, size, onTouch, onText, onKeys, onAgain }: ScreenProps) {
  const glass = useRef<HTMLDivElement>(null)
  const finger = useRef<{ id: number; at: Point } | null>(null)
  /** Lifts the finger the wheel moves. */
  const restWheel = useRef(() => {})
  const touch = useRef(onTouch)
  touch.current = onTouch
  const shown = picture.state === 'live' || picture.state === 'stills'

  const at = (e: { clientX: number; clientY: number }): Point | null => {
    const box = canvas.current?.getBoundingClientRect()
    if (!box?.width || !box.height) return null
    return { x: inside((e.clientX - box.left) / box.width), y: inside((e.clientY - box.top) / box.height) }
  }

  const down = (e: React.PointerEvent<HTMLDivElement>) => {
    glass.current?.focus()
    const point = at(e)
    if (!shown || !point || e.button !== 0 || finger.current) return
    e.preventDefault()
    restWheel.current()
    e.currentTarget.setPointerCapture(e.pointerId)
    finger.current = { id: e.pointerId, at: point }
    onTouch('down', point.x, point.y)
  }
  const move = (e: React.PointerEvent<HTMLDivElement>) => {
    const point = at(e)
    if (finger.current?.id !== e.pointerId || !point) return
    finger.current.at = point
    onTouch('move', point.x, point.y)
  }
  const up = (e: React.PointerEvent<HTMLDivElement>) => {
    if (finger.current?.id !== e.pointerId) return
    const { x, y } = finger.current.at
    finger.current = null
    onTouch('up', x, y)
  }

  // The wheel is a finger that drags, and lifts once the wheel rests.
  useEffect(() => {
    const target = glass.current
    if (!target || !shown) return
    let drag: { at: Point; timer: number } | null = null
    const lift = () => {
      if (!drag) return
      window.clearTimeout(drag.timer)
      touch.current('up', drag.at.x, drag.at.y)
      drag = null
    }
    restWheel.current = lift
    const wheel = (e: WheelEvent) => {
      const box = canvas.current?.getBoundingClientRect()
      const start = at(e)
      // With Ctrl it is the browser's own zoom.
      if (!box || !start || e.ctrlKey || finger.current) return
      e.preventDefault()
      if (drag) window.clearTimeout(drag.timer)
      else {
        drag = { at: start, timer: 0 }
        touch.current('down', start.x, start.y)
      }
      const line = e.deltaMode === 1 ? 16 : 1
      drag.at = {
        x: inside(drag.at.x - (e.deltaX * line) / box.width),
        y: inside(drag.at.y - (e.deltaY * line) / box.height),
      }
      touch.current('move', drag.at.x, drag.at.y)
      drag.timer = window.setTimeout(lift, WHEEL_IDLE_MS)
    }
    target.addEventListener('wheel', wheel, { passive: false })
    return () => {
      target.removeEventListener('wheel', wheel)
      lift()
      restWheel.current = () => {}
    }
  }, [shown, canvas])

  // Whatever takes the screen away, no finger stays on it.
  useEffect(() => {
    const lift = () => {
      if (finger.current) touch.current('up', finger.current.at.x, finger.current.at.y)
      finger.current = null
    }
    window.addEventListener('pagehide', lift)
    return () => {
      window.removeEventListener('pagehide', lift)
      lift()
    }
  }, [])

  const key = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key === 'Escape' && e.shiftKey) {
      e.preventDefault()
      return glass.current?.blur()
    }
    // Pasting comes as an event of its own.
    if (!shown || ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'v')) return
    const held = [e.metaKey && 'cmd', e.ctrlKey && 'ctrl', e.altKey && 'alt'].filter(Boolean) as string[]
    const named = NAMED[e.key]
    if (!named && e.key.length !== 1) return
    e.preventDefault()
    if (named) return onKeys([...held, ...(e.shiftKey ? ['shift'] : []), named])
    if (held.length === 0) return onText(e.key)
    // The key itself, not what it writes with Alt.
    const plain = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(e.code)
    onKeys([...held, (plain?.[1] ?? plain?.[2] ?? e.key).toLowerCase()])
  }

  const paste = (e: React.ClipboardEvent<HTMLDivElement>) => {
    const text = e.clipboardData.getData('text/plain')
    if (!text || !shown) return
    e.preventDefault()
    onText(text)
  }

  const ratio = size ? size.width / size.height : 1206 / 2622
  return (
    <div className="devices-ui-fit">
      <div className="devices-ui-screen" style={{ '--devices-ui-ratio': ratio } as React.CSSProperties}>
        <div
          ref={glass}
          role="application"
          // biome-ignore lint/a11y/noNoninteractiveTabindex: the live screen passes on touch and typing; focus is how typing gets there
          tabIndex={0}
          aria-label="Device screen: drag to touch, type to use the keyboard, Shift+Escape to leave"
          className="devices-ui-glass"
          data-live={shown ? 'true' : undefined}
          onPointerDown={down}
          onPointerMove={move}
          onPointerUp={up}
          onPointerCancel={up}
          onLostPointerCapture={up}
          onContextMenu={(e) => e.preventDefault()}
          onKeyDown={key}
          onPaste={paste}
        >
          <canvas ref={canvas} className="devices-ui-canvas" data-shown={shown ? 'true' : undefined} />
          {shown ? null : (
            <div className="devices-ui-note" role="status">
              <p>{picture.state === 'gone' ? `No picture: ${picture.why}` : 'Connecting…'}</p>
              {picture.state === 'gone' ? (
                <Button variant="secondary" size="sm" onClick={onAgain}>
                  Try again
                </Button>
              ) : null}
            </div>
          )}
        </div>
      </div>
    </div>
  )
}
