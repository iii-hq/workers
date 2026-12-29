import { type RefObject, useEffect, useState } from 'react'
import { useMediaQuery } from '@/hooks/use-media-query'
import { cn } from '@/lib/utils'
import { TOUCH_KEYS, type TouchKey, type TouchModifier } from './touch-keys'

/**
 * A row of keys under the terminal, while it has the focus on a touch screen:
 * that is when the on-screen keyboard is up.
 */
export function TouchKeys({
  terminal,
  modifier,
  onKey,
}: {
  terminal: RefObject<HTMLElement | null>
  modifier: TouchModifier | null
  onKey: (key: TouchKey) => void
}) {
  const touch = useMediaQuery('(pointer: coarse)')
  const typing = useFocusWithin(terminal, touch)
  useRoomForKeyboard(terminal, typing)
  if (!typing) return null
  return (
    <div
      role="toolbar"
      aria-label="Terminal keys"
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
            // The focus stays in the terminal, or the keyboard would close.
            onMouseDown={(event) => event.preventDefault()}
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

/**
 * On an iPhone the keyboard covers the page instead of making it smaller. The
 * terminal keeps free what of it lies underneath, so that its last lines and
 * the keys stay in sight.
 */
function useRoomForKeyboard(
  ref: RefObject<HTMLElement | null>,
  enabled: boolean,
): void {
  useEffect(() => {
    const node = ref.current
    const viewport = window.visualViewport
    if (!enabled || !node || !viewport) return
    let frame = 0
    const fit = () => {
      frame = 0
      // Zoomed in, the visible part is smaller without a keyboard.
      const covered =
        viewport.scale > 1.001
          ? 0
          : node.getBoundingClientRect().bottom -
            (viewport.offsetTop + viewport.height)
      node.style.paddingBottom = covered > 1 ? `${Math.round(covered)}px` : ''
    }
    const soon = () => {
      frame ||= requestAnimationFrame(fit)
    }
    fit()
    viewport.addEventListener('resize', soon)
    viewport.addEventListener('scroll', soon)
    return () => {
      cancelAnimationFrame(frame)
      viewport.removeEventListener('resize', soon)
      viewport.removeEventListener('scroll', soon)
      node.style.paddingBottom = ''
    }
  }, [ref, enabled])
}
