import { readDiffPrefs, subscribeDiffPrefs } from '@iii-workers/editor-prefs'

/** Keeps the page's diff colours (`index.css`) on what this device chose. */
export function followDiffColors(): () => void {
  const apply = () => {
    const { diffColorScheme } = readDiffPrefs()
    if (diffColorScheme === 'red-green')
      delete document.documentElement.dataset.diffColorScheme
    else document.documentElement.dataset.diffColorScheme = diffColorScheme
  }
  apply()
  return subscribeDiffPrefs(apply)
}
