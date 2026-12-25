/* What a preview worked out about a file, and where its reader was. It lives
   on the file's cache entry: switching tabs away and back neither reads the
   file again nor loses the place, and closing the tab frees it. */

import type { Host } from '@iii-dev/console-ui'

export interface PreviewState {
  /** What `model` was made from: the file's name decides how its text is
      read, and a renamed file keeps its cache entry. */
  path?: string
  source?: string
  model?: unknown
  /** The viewer's own notes: scroll position, selected cell. */
  place?: object
}

/** A file as its preview gets it. */
export interface PreviewFile {
  host: Host
  path: string
  contents: string
  state: PreviewState
  /** Lines read, when the file was too large to read whole; 0 when not even
      its first line fits. */
  firstLines?: number
  /** Some bytes were not UTF-8 and read as `�`. */
  lossy?: boolean
  onShowSource: () => void
}

/** `make()`, once per name and text. */
export function previewModel<T>(state: PreviewState, path: string, source: string, make: () => T): T {
  if (state.path !== path) state.place = undefined
  if (state.path !== path || state.source !== source || state.model === undefined) {
    state.model = make()
    state.path = path
    state.source = source
  }
  return state.model as T
}

export function previewPlace<T extends object>(state: PreviewState): Partial<T> {
  state.place ??= {}
  return state.place as Partial<T>
}
