/* How the person at this screen likes to read a diff. One value for every
   diff in the console: the chat, the IDE and each worker page. It is kept per
   device, like the theme and the code size: side by side fits a wide screen
   and not a phone, and the colours belong to the eyes in front of it.

   Names, values and the whitespace rule are T3 Code's (see `ade/NOTICE`). */

import { createPrefStore } from './pref-store'

export type DiffLayout = 'stacked' | 'split'
export type DiffColorScheme = 'red-green' | 'blue-orange'

export interface DiffPrefs {
  diffLayout: DiffLayout
  diffColorScheme: DiffColorScheme
  /** What a diff starts with. Its own menu can differ until it is closed. */
  diffIgnoreWhitespace: boolean
  /** Where several files stand below each other, they start folded. */
  diffFilesCollapsed: boolean
  /** Leaves tests, and what they need, out of the files of a change. */
  diffHideTestFiles: boolean
  /** Leaves out the files that somebody has ticked as viewed. */
  diffHideViewedFiles: boolean
}

export const DEFAULT_DIFF_PREFS: DiffPrefs = {
  diffLayout: 'stacked',
  diffColorScheme: 'red-green',
  diffIgnoreWhitespace: false,
  diffFilesCollapsed: false,
  diffHideTestFiles: false,
  diffHideViewedFiles: false,
}

const store = createPrefStore<DiffPrefs>({
  key: 'iii::diff-prefs',
  event: 'iii:diff-prefs',
  defaults: DEFAULT_DIFF_PREFS,
  parse: (value) => ({
    // Each worker page has a copy of this: an older one keeps what it doesn't know.
    ...value,
    diffLayout: value.diffLayout === 'split' ? 'split' : 'stacked',
    diffColorScheme: value.diffColorScheme === 'blue-orange' ? 'blue-orange' : 'red-green',
    diffIgnoreWhitespace: value.diffIgnoreWhitespace === true,
    diffFilesCollapsed: value.diffFilesCollapsed === true,
    diffHideTestFiles: value.diffHideTestFiles === true,
    diffHideViewedFiles: value.diffHideViewedFiles === true,
  }),
})

export const readDiffPrefs = store.read
export const writeDiffPrefs = store.write
export const subscribeDiffPrefs = store.subscribe
export const useDiffPrefs = store.use
export const isDiffPrefSet = store.isSet

/** What `git diff -w` ignores, wherever it stands in the line. Unicode
    spaces and the byte order mark are real changes. */
export function withoutWhitespace(line: string): string {
  return line.replace(/[ \t\r\n]/g, '')
}
