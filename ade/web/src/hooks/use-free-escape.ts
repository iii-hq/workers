import { type RefObject, useCallback, useRef } from 'react'

interface CloseDetails {
  reason: string
  event: Event
  cancel: () => void
  allowPropagation: () => void
}
interface Actions {
  unmount: () => void
  close: () => void
}

/**
 * For what opens by itself under the mouse (a tooltip, a picture's preview):
 * nobody presses Escape for it. Base UI would claim the key and keep it from
 * the rest of the page, so the first Escape beside a hovered button closed the
 * hint and didn't stop the agent. With these two props on its `Root` it closes
 * and leaves the key free.
 */
export function useFreeEscape<Details extends CloseDetails>(
  onOpenChange?: (open: boolean, details: Details) => void,
  givenActions?: RefObject<Actions | null>,
) {
  const ownActions = useRef<Actions | null>(null)
  const actionsRef = givenActions ?? ownActions
  // With the focus on the trigger Base UI hears the key twice, there and on the
  // document.
  const closedBy = useRef<Event | null>(null)
  return {
    actionsRef,
    onOpenChange: useCallback(
      (open: boolean, details: Details) => {
        if (open || details.reason !== 'escape-key') {
          onOpenChange?.(open, details)
          return
        }
        details.cancel()
        details.allowPropagation()
        if (closedBy.current === details.event) return
        closedBy.current = details.event
        // Closes without the key, and asks `onOpenChange` once more.
        actionsRef.current?.close()
      },
      [onOpenChange, actionsRef],
    ),
  }
}
