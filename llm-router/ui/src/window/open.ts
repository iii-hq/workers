/** Opening the window from the command palette, which knows nothing of React. */

type Listener = (kind: string | null) => void
let listener: Listener | null = null

/** `null` keeps the kind that was chosen last. */
export const openWindow = (kind: string | null) => listener?.(kind)

export function onOpenWindow(next: Listener): () => void {
  listener = next
  return () => {
    if (listener === next) listener = null
  }
}
