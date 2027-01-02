import { type RefObject, useEffect } from 'react'
import { type LiveStream, modifierBits, VIEWER_COMMAND_BIT } from '../lib/live-stream'
import { usesInputMethod } from './typing'

/**
 * Raw input for the WebRTC live view: every mouse, wheel and key event on
 * the surface goes to the stream's data channel as it happens, the way a
 * remote desktop forwards it — not as `browser::act` calls. There is no
 * click delay (the page tells a double click by its click count), no
 * scroll or typing batch window, and hover, drags, text selection and
 * modifier chords reach the page. Native listeners, so no React render per
 * event.
 */

/** Chords that belong to the page rather than to the console: editing and
 * caret movement. Every other Cmd/Ctrl chord is left to the console (its
 * shortcuts, the browser pane's find bar); copy, cut and paste arrive as
 * clipboard events instead. */
const PAGE_CHORDS: ReadonlySet<string> = new Set([
  'KeyA',
  'KeyZ',
  'KeyY',
  'KeyB',
  'KeyI',
  'KeyU',
  'ArrowLeft',
  'ArrowRight',
  'ArrowUp',
  'ArrowDown',
  'Backspace',
  'Delete',
  'Enter',
  'Home',
  'End',
])

/** One character a key types, if it types one. */
function typedText(e: KeyboardEvent): string | undefined {
  if (e.key === 'Enter') return '\r'
  if (e.metaKey || e.ctrlKey) return undefined
  return [...e.key].length === 1 ? e.key : undefined
}

/** The rendered picture's rect inside an `object-fit: contain` video. */
function pictureRect(video: HTMLVideoElement) {
  const naturalWidth = video.videoWidth
  const naturalHeight = video.videoHeight
  if (naturalWidth <= 0 || naturalHeight <= 0) return null
  const box = video.getBoundingClientRect()
  if (box.width <= 0 || box.height <= 0) return null
  const scale = Math.min(box.width / naturalWidth, box.height / naturalHeight)
  const width = naturalWidth * scale
  const height = naturalHeight * scale
  return {
    left: box.left + (box.width - width) / 2,
    top: box.top + (box.height - height) / 2,
    width,
    height,
  }
}

/** Client point -> page CSS point; outside the picture, null unless
 * `clamp` (a drag that left the pane keeps tracking at the edge). */
export function streamPoint(
  video: HTMLVideoElement | null,
  stream: LiveStream,
  clientX: number,
  clientY: number,
  clamp = false,
): { x: number; y: number } | null {
  if (!video) return null
  const rect = pictureRect(video)
  const { width, height } = stream.viewport
  if (!rect || width <= 0 || height <= 0) return null
  // The picture shows `videoWidth / density` CSS pixels of the page: right
  // after a resize the frame on screen is still the old size while the
  // viewport is already the new one, and a point must land where it shows.
  const d = stream.densityOf(video.videoWidth, video.videoHeight)
  const shownWidth = d > 0 ? video.videoWidth / d : width
  const shownHeight = d > 0 ? video.videoHeight / d : height
  let relX = (clientX - rect.left) / rect.width
  let relY = (clientY - rect.top) / rect.height
  if (relX < 0 || relX > 1 || relY < 0 || relY > 1) {
    if (!clamp) return null
    relX = Math.min(1, Math.max(0, relX))
    relY = Math.min(1, Math.max(0, relY))
  }
  // Sub-pixel precision: CDP takes fractional CSS pixels, and rounding
  // here would make a 2x-dense picture's pointer jump in whole pixels.
  return {
    x: Math.min(width - 0.01, relX * shownWidth),
    y: Math.min(height - 0.01, relY * shownHeight),
  }
}

export function useStreamInput(
  surfaceRef: RefObject<HTMLDivElement | null>,
  videoRef: RefObject<HTMLVideoElement | null>,
  stream: LiveStream | null,
  active: boolean,
): void {
  useEffect(() => {
    const surface = surfaceRef.current
    if (!surface || !stream || !active) return
    const point = (e: MouseEvent, clamp = false) =>
      streamPoint(videoRef.current, stream, e.clientX, e.clientY, clamp)

    // The page's cursor shape, drawn by the console's own pointer: the
    // picture never carries a cursor, so there is exactly one.
    stream.cursorListener = (cursor) => {
      surface.style.cursor = cursor
    }

    let buttons = 0
    const held = new Map<string, KeyboardEvent>()

    const onWindowMove = (e: MouseEvent) => {
      const pt = point(e, true)
      if (pt) stream.move(pt.x, pt.y, e.buttons, modifierBits(e))
    }
    const onWindowUp = (e: MouseEvent) => {
      const pt = point(e, true)
      buttons = e.buttons
      if (pt) stream.press(false, pt.x, pt.y, e.button, e.buttons, e.detail, modifierBits(e))
      if (buttons === 0) {
        window.removeEventListener('mousemove', onWindowMove, true)
        window.removeEventListener('mouseup', onWindowUp, true)
      }
    }
    const onDown = (e: MouseEvent) => {
      const pt = point(e)
      if (!pt) return
      e.preventDefault()
      if (!surface.contains(document.activeElement)) surface.focus({ preventScroll: true })
      if (buttons === 0) {
        // Until every button is up the page owns the pointer, inside the
        // pane or not, like a native drag.
        window.addEventListener('mousemove', onWindowMove, true)
        window.addEventListener('mouseup', onWindowUp, true)
      }
      buttons = e.buttons
      stream.press(true, pt.x, pt.y, e.button, e.buttons, e.detail, modifierBits(e))
    }
    const onMove = (e: MouseEvent) => {
      if (buttons !== 0) return // the window listener has it
      const pt = point(e)
      if (pt) stream.move(pt.x, pt.y, 0, modifierBits(e))
    }
    const onContextMenu = (e: MouseEvent) => {
      if (point(e)) e.preventDefault()
    }
    const onWheel = (e: WheelEvent) => {
      const pt = point(e)
      if (!pt) return
      e.preventDefault()
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? stream.viewport.height : 1
      stream.wheel(pt.x, pt.y, e.deltaX * unit, e.deltaY * unit, modifierBits(e))
    }
    const onKeyDown = (e: KeyboardEvent) => {
      // Shift+Escape is the one way out of the surface.
      if (e.key === 'Escape' && e.shiftKey) {
        e.preventDefault()
        e.stopPropagation()
        if (e.target instanceof HTMLElement) e.target.blur()
        return
      }
      // Let the local keyboard finish a character, including Option and AltGr.
      if (usesInputMethod(e) || (e.altKey && [...e.key].length === 1) || e.getModifierState('AltGraph')) return
      if ((e.metaKey || e.ctrlKey) && !PAGE_CHORDS.has(e.code)) return
      e.preventDefault()
      e.stopPropagation()
      held.set(e.code, e)
      stream.key(true, e, modifierBits(e), typedText(e))
    }
    const onKeyUp = (e: KeyboardEvent) => {
      if (!held.has(e.code)) return
      held.delete(e.code)
      e.preventDefault()
      stream.key(false, e, modifierBits(e))
    }
    const releaseAll = () => {
      // Focus left mid-chord: the page must not think a key is still down.
      for (const e of held.values()) stream.key(false, e, 0)
      held.clear()
    }
    const onCopy = (e: ClipboardEvent) => {
      if (!stream.selection) return
      e.preventDefault()
      e.clipboardData?.setData('text/plain', stream.selection)
    }
    const onCut = (e: ClipboardEvent) => {
      if (!stream.selection) return
      onCopy(e)
      // The page cuts its own current selection: a cached selection can be
      // stale, and a Backspace would then delete text nobody selected.
      const cut = { key: 'x', code: 'KeyX', keyCode: 88, location: 0, repeat: false }
      stream.key(true, cut, VIEWER_COMMAND_BIT)
      stream.key(false, cut, VIEWER_COMMAND_BIT)
    }

    surface.addEventListener('mousedown', onDown)
    surface.addEventListener('mousemove', onMove)
    surface.addEventListener('contextmenu', onContextMenu)
    surface.addEventListener('wheel', onWheel, { passive: false })
    surface.addEventListener('keydown', onKeyDown)
    surface.addEventListener('keyup', onKeyUp)
    surface.addEventListener('focusout', releaseAll)
    surface.addEventListener('copy', onCopy)
    surface.addEventListener('cut', onCut)
    return () => {
      stream.cursorListener = null
      surface.style.cursor = ''
      releaseAll()
      window.removeEventListener('mousemove', onWindowMove, true)
      window.removeEventListener('mouseup', onWindowUp, true)
      surface.removeEventListener('mousedown', onDown)
      surface.removeEventListener('mousemove', onMove)
      surface.removeEventListener('contextmenu', onContextMenu)
      surface.removeEventListener('wheel', onWheel)
      surface.removeEventListener('keydown', onKeyDown)
      surface.removeEventListener('keyup', onKeyUp)
      surface.removeEventListener('focusout', releaseAll)
      surface.removeEventListener('copy', onCopy)
      surface.removeEventListener('cut', onCut)
    }
  }, [surfaceRef, videoRef, stream, active])
}

/** Phone keyboards can edit without a corresponding keydown. */
export function streamPress(stream: LiveStream, key: 'Enter' | 'Backspace') {
  const keyCode = key === 'Enter' ? 13 : 8
  const event = { key, code: key, keyCode, location: 0, repeat: false }
  stream.key(true, event, 0, key === 'Enter' ? '\r' : undefined)
  stream.key(false, event, 0)
}
