import { type RefObject, useEffect, useState } from 'react'
import { useMediaQuery } from '@/hooks/use-media-query'
import { cn } from '@/lib/utils'
import { TOUCH_KEYS, type TouchKey, type TouchModifier } from './touch-keys'

/**
 * A row of keys under the terminal, while it has the focus on a touch screen.
 * Nothing tells whether the on-screen keyboard is really up, so a tablet with a
 * keyboard of its own shows them too.
 */
export function TouchKeys({
  terminal,
  modifier,
  onKey,
  onHide,
}: {
  terminal: RefObject<HTMLElement | null>
  modifier: TouchModifier | null
  onKey: (key: TouchKey) => void
  onHide: () => void
}) {
  const touch = useMediaQuery('(pointer: coarse)')
  const typing = useFocusWithin(terminal, touch)
  useRoomForKeyboard(terminal, typing)
  useEffect(() => {
    if (!typing) onHide()
  }, [typing, onHide])
  if (!typing) return null
  return (
    <div
      role="toolbar"
      aria-label="Terminal keys"
      data-terminal-keys=""
      // The focus stays in the terminal, or the keyboard would close.
      onMouseDown={(event) => event.preventDefault()}
      className="order-last flex shrink-0 gap-1 overflow-x-auto border-edge border-t p-1 font-sans [scrollbar-width:none]"
    >
      {TOUCH_KEYS.map((key) => {
        const armed = 'modifier' in key && key.modifier === modifier
        return (
          <button
            key={key.id}
            type="button"
            aria-label={key.name}
            aria-pressed={'modifier' in key ? armed : undefined}
            onClick={() => onKey(key)}
            className={cn(
              'h-11 min-w-11 shrink-0 touch-manipulation rounded-md px-3 text-sm',
              armed ? 'bg-ink text-bg' : 'bg-surface-hover text-ink',
            )}
          >
            {key.label}
          </button>
        )
      })}
    </div>
  )
}

function useFocusWithin(
  ref: RefObject<HTMLElement | null>,
  enabled: boolean,
): boolean {
  const [within, setWithin] = useState(false)
  useEffect(() => {
    const node = ref.current
    if (!enabled || !node) return
    const look = () => setWithin(node.contains(document.activeElement))
    // `focusout` comes before the next element has the focus.
    const left = (event: FocusEvent) =>
      setWithin(node.contains(event.relatedTarget as Node | null))
    look()
    node.addEventListener('focusin', look)
    node.addEventListener('focusout', left)
    return () => {
      node.removeEventListener('focusin', look)
      node.removeEventListener('focusout', left)
      setWithin(false)
    }
  }, [ref, enabled])
  return within
}

/** The keys and a few lines: with less left in sight, no room is made. */
const LEAST_HEIGHT = 120
/** While the page is panned: the program is told a new size only at the end. */
const PAN_SETTLES_MS = 120

/**
 * On an iPhone the keyboard covers the page instead of making it smaller. The
 * terminal keeps free what of it lies underneath, so that its last lines and
 * the keys stay in sight. Where less than `LEAST_HEIGHT` would be left it stays
 * as it is: the browser moves the page to it.
 */
function useRoomForKeyboard(
  ref: RefObject<HTMLElement | null>,
  enabled: boolean,
): void {
  useEffect(() => {
    const node = ref.current
    const viewport = window.visualViewport
    if (!enabled || !node || !viewport) return
    let timer = 0
    const fit = () => {
      const { top, bottom } = node.getBoundingClientRect()
      const visibleBottom = viewport.offsetTop + viewport.height
      const covered = Math.round(bottom - visibleBottom)
      const makeRoom =
        // Zoomed in, the visible part is smaller without a keyboard.
        viewport.scale <= 1.001 &&
        covered > 1 &&
        visibleBottom - top >= LEAST_HEIGHT
      node.style.paddingBottom = makeRoom ? `${covered}px` : ''
    }
    const settle = () => {
      window.clearTimeout(timer)
      timer = window.setTimeout(fit, PAN_SETTLES_MS)
    }
    fit()
    viewport.addEventListener('resize', settle)
    viewport.addEventListener('scroll', settle)
    return () => {
      window.clearTimeout(timer)
      viewport.removeEventListener('resize', settle)
      viewport.removeEventListener('scroll', settle)
      node.style.paddingBottom = ''
    }
  }, [ref, enabled])
}
