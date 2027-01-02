/**
 * Clipboard writes that survive insecure origins (`http://<LAN-IP>`, where
 * `navigator.clipboard` is undefined). The implementation is the shared
 * `@iii-dev/console-ui/format` one so workers and the Console copy alike.
 */
import { copyText } from '@iii-dev/console-ui/format'
import { stackedToast, toastManager } from '@/components/ui/Toast'
import { announce } from '@/lib/announce'

/** One message for all failed copies: a second one doesn't stack on it. */
const COPY_FAILED = 'copy-failed'
const FAILED = "Couldn't copy"

interface CopyPlace {
  /** The button itself shows a failure: no message in the corner. */
  showsFailure?: boolean
  /** The place has a line for screen readers: nothing is said for it. */
  speaks?: boolean
}

/**
 * Copy, and say how it went (`sayCopied`). The result is whether it worked;
 * it never throws.
 */
export async function copyTextToClipboard(
  text: string,
  place?: CopyPlace,
): Promise<boolean> {
  const ok = await copyText(text)
  sayCopied(ok, place)
  return ok
}

/**
 * A copy that failed says so in the corner, or the person pastes what they had
 * copied before. A screen reader hears one that worked.
 */
export function sayCopied(
  ok: boolean,
  { showsFailure = false, speaks = false }: CopyPlace = {},
): void {
  if (ok) toastManager.close(COPY_FAILED)
  if (ok || showsFailure) {
    if (!speaks) announce(ok ? 'Copied' : FAILED)
    return
  }
  toastManager.add({
    ...stackedToast({
      type: 'error',
      title: FAILED,
      description:
        'The browser did not allow it. The clipboard still has what was in it before.',
      priority: 'high',
      data: { hideCopyButton: true },
    }),
    id: COPY_FAILED,
  })
}
