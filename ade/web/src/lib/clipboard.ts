import { copyText } from '@iii-dev/console-ui/format'

/**
 * Clipboard writes that survive insecure origins (`http://<LAN-IP>`, where
 * `navigator.clipboard` is undefined). The implementation is the shared
 * `@iii-dev/console-ui/format` one so workers and the Console copy alike.
 */
export { copyText as copyTextToClipboard } from '@iii-dev/console-ui/format'

/**
 * Copies a text that is still being fetched. A browser lets a page write to the
 * clipboard only right after a click, and Safari forgets the click while the
 * page waits: it takes the promise instead. False: nothing was copied. Rejects
 * when the text can't be had.
 */
export async function copyTextWhenReady(
  text: Promise<string>,
): Promise<boolean> {
  if (typeof ClipboardItem === 'undefined' || !navigator.clipboard?.write) {
    return copyText(await text)
  }
  const blob = text.then((value) => new Blob([value], { type: 'text/plain' }))
  // The browser may refuse before the text fails: then nobody else listens.
  blob.catch(() => {})
  try {
    await navigator.clipboard.write([new ClipboardItem({ 'text/plain': blob })])
    return true
  } catch {
    // A browser that wants the text itself, or the text that failed.
    return copyText(await text)
  }
}
