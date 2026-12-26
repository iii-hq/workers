/**
 * The picker's shortcuts, over everything else on the page while it is open:
 * ⌘1 to ⌘9 pick a row, ⌘⇧↑ and ⌘⇧↓ go to the harness before and after.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { type RefObject, useEffect, useRef } from 'react'
import { bindingMatchesEvent, formatBinding } from '@/lib/keybindings/bindings'

const JUMPS = Array.from({ length: 9 }, (_, index) => `Mod+${index + 1}`)
const PREVIOUS_PROVIDER = 'Mod+Shift+ArrowUp'
const NEXT_PROVIDER = 'Mod+Shift+ArrowDown'

export const MODEL_PICKER_JUMPS = JUMPS.length
export const jumpLabel = (index: number) => formatBinding(JUMPS[index]).join('')

export function usePickerShortcuts(
  content: RefObject<HTMLElement | null>,
  handlers: {
    onJump: (index: number) => void
    onAdjacentProvider: (direction: 1 | -1) => void
  },
) {
  const latest = useRef(handlers)
  useEffect(() => {
    latest.current = handlers
  })
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.defaultPrevented ||
        event.repeat ||
        event.isComposing ||
        event.keyCode === 229
      )
        return
      // The command palette or a question over the picker has the keys.
      const dialog =
        event.target instanceof Element
          ? event.target.closest('[role="dialog"], [role="alertdialog"]')
          : null
      if (dialog && !dialog.contains(content.current)) return
      const jump = JUMPS.findIndex((key) => bindingMatchesEvent(key, event))
      const direction = bindingMatchesEvent(NEXT_PROVIDER, event)
        ? 1
        : bindingMatchesEvent(PREVIOUS_PROVIDER, event)
          ? -1
          : null
      if (jump < 0 && direction === null) return
      // Also with no such row: the browser would change its tab instead.
      event.preventDefault()
      event.stopPropagation()
      if (direction !== null) latest.current.onAdjacentProvider(direction)
      else latest.current.onJump(jump)
    }
    // Capture gives picker shortcuts priority over the composer.
    window.addEventListener('keydown', onKeyDown, true)
    return () => window.removeEventListener('keydown', onKeyDown, true)
  }, [content])
}
