/** A file that is written again while its page is open. */
import { createEffect, createSignal, iii, untrack } from '@iii-dev/native-ui'
import { type Stored, storage } from './api'

/** How often a file is asked about again before what went wrong with it is left on screen. */
const TRIES = 3

/**
 * `file` as it is now, and what to call with an error of the piece that shows it: when somebody wrote the file again,
 * the new version takes the old one's place.
 */
export function asItIs(file: () => Stored): [now: () => Stored, wrong: (why: string) => void] {
  const [newer, setNewer] = createSignal<Stored | null>(null)
  let tries = 0
  const name = () => `${file().bucket}/${file().key}`
  createEffect((was: string | undefined) => {
    // The folder that was read again may have a version that is newer still.
    const is = `${name()}/${file().etag}`
    if (is !== was) {
      tries = 0
      untrack(() => setNewer(null))
    }
    return is
  })
  const now = () => {
    const n = newer()
    return n && `${n.bucket}/${n.key}` === name() ? n : file()
  }
  const wrong = (why: string) => {
    if (!why.includes('SOURCE_CHANGED') || tries++ >= TRIES) return
    const f = now()
    storage.head(f.bucket, f.key).then(
      ({ size, etag, last_modified, content_type }) => {
        if (etag !== f.etag) setNewer({ ...f, size, etag, last_modified, content_type })
      },
      (error) => iii.reportError(error),
    )
  }
  return [now, wrong]
}
