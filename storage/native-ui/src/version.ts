/** A file that is written again while its page is open. */
import { createEffect, createSignal, iii, untrack } from '@iii-dev/native-ui'
import { type Stored, storage } from './api'

/** How often a file is asked about again before what went wrong with it is left on screen. */
const TRIES = 3

/**
 * `file` as it is now (none while it isn't known), and what to call with an error of the piece that shows it: when
 * somebody wrote the file again, the new version takes the old one's place.
 */
export function asItIs<F extends Stored | undefined>(
  file: () => F,
): [now: () => F | Stored, wrong: (why: string) => void] {
  const [newer, setNewer] = createSignal<Stored | null>(null)
  let tries = 0
  /** The newest question: an answer to one before it says nothing of the file that is shown now. */
  let asked = 0
  const nameOf = (f: Stored | undefined) => f && `${f.bucket}/${f.key}`
  createEffect((was: string | undefined) => {
    // The folder that was read again may have a version that is newer still.
    const is = `${nameOf(file())}/${file()?.etag}`
    if (is !== was) {
      tries = 0
      asked++
      untrack(() => setNewer(null))
    }
    return is
  })
  const now = () => {
    const n = newer()
    return n && nameOf(n) === nameOf(file()) ? n : file()
  }
  const wrong = (why: string) => {
    const f = now()
    if (!f || !why.includes('SOURCE_CHANGED') || tries++ >= TRIES) return
    const mine = ++asked
    storage.head(f.bucket, f.key).then(
      ({ size, etag, last_modified, content_type }) => {
        if (mine === asked && etag !== f.etag) setNewer({ ...f, size, etag, last_modified, content_type })
      },
      (error) => iii.reportError(error),
    )
  }
  return [now, wrong]
}
