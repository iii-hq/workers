import type { KeyboardEvent } from 'react'
import { matchesKeybinding } from '@/lib/keybindings/registry'

/** Keys pressed on a button in a row are not for the list; the palette's are for the page. */
export function keepTyped(event: KeyboardEvent) {
  if (
    event.key !== 'Escape' &&
    !matchesKeybinding('palette.toggle', event.nativeEvent)
  )
    event.stopPropagation()
}
