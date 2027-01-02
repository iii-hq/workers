/** Whether this browser can hand text to the system's share sheet: only over
 *  https or on localhost, and not in a frame that isn't allowed to. */
export function canShareText(): boolean {
  return (
    typeof navigator !== 'undefined' &&
    typeof navigator.share === 'function' &&
    navigator.canShare?.({ text: 'a reply' }) !== false
  )
}

/**
 * Open the system's share sheet with `text`. Call it straight from the click:
 * the browser refuses it once the tap is over.
 */
export async function shareText(text: string): Promise<void> {
  try {
    await navigator.share({ text })
  } catch (error) {
    // Closing the sheet without picking an app is no failure.
    if (error instanceof DOMException && error.name === 'AbortError') return
    console.error('Could not share the reply.', error)
  }
}
