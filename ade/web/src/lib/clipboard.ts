/**
 * Clipboard writes that survive insecure origins (`http://<LAN-IP>`, where
 * `navigator.clipboard` is undefined). The implementation is the shared
 * `@iii-dev/console-ui/format` one so workers and the Console copy alike.
 */
export { copyText as copyTextToClipboard } from '@iii-dev/console-ui/format'

/**
 * Copy the same thing as HTML and as plain text; the place it is pasted into
 * takes what it knows. False when the HTML could not go along.
 */
export async function copyHtmlToClipboard(
  html: string,
  text: string,
): Promise<boolean> {
  const flavors = {
    // Without it Windows apps read the bytes in their own encoding.
    'text/html': `<meta charset="utf-8">${html}`,
    'text/plain': text,
  }
  if (typeof ClipboardItem !== 'undefined' && navigator.clipboard?.write) {
    try {
      const blobs = Object.entries(flavors).map(([type, data]) => [
        type,
        new Blob([data], { type }),
      ])
      await navigator.clipboard.write([
        new ClipboardItem(Object.fromEntries(blobs)),
      ])
      return true
    } catch {
      // Permissions can reject even on secure origins: try the fallback.
    }
  }
  return copyWithEvent(flavors)
}

/** Pictures go only through `navigator.clipboard`, which plain http lacks. */
export const canCopyPictures = () =>
  typeof ClipboardItem !== 'undefined' && !!navigator.clipboard?.write

/** Copy the PNG `draw` makes. */
export async function copyPictureToClipboard(
  draw: () => Promise<Blob>,
): Promise<boolean> {
  try {
    const png = draw()
    // The clipboard can refuse before it reads the picture; that is the error then.
    void png.catch(() => undefined)
    // The promise, not the picture: Safari takes nothing that begins after a wait.
    await navigator.clipboard.write([new ClipboardItem({ 'image/png': png })])
    return true
  } catch (cause) {
    console.error('a picture could not be copied', cause)
    return false
  }
}

/**
 * The way without `navigator.clipboard`: the browser's own copy, answered with
 * our flavors. It copies only while something is selected, so a hidden word
 * is; focus stays where it is, or an open menu would close.
 */
function copyWithEvent(flavors: Record<string, string>): boolean {
  const selection = document.getSelection()
  if (!selection) return false
  const ranges = Array.from({ length: selection.rangeCount }, (_, index) =>
    selection.getRangeAt(index),
  )
  const word = document.createElement('span')
  word.textContent = 'copy'
  word.setAttribute('aria-hidden', 'true')
  word.style.cssText =
    'position:fixed;top:0;opacity:0;-webkit-user-select:text;user-select:text'
  let copied = false
  const answer = (event: ClipboardEvent) => {
    if (!event.clipboardData) return
    for (const [type, data] of Object.entries(flavors)) {
      event.clipboardData.setData(type, data)
    }
    event.preventDefault()
    event.stopPropagation()
    copied = true
  }
  document.body.append(word)
  document.addEventListener('copy', answer, true)
  try {
    selection.selectAllChildren(word)
    return document.execCommand('copy') && copied
  } catch {
    return false
  } finally {
    document.removeEventListener('copy', answer, true)
    word.remove()
    selection.removeAllRanges()
    for (const range of ranges) selection.addRange(range)
  }
}
