const KEY = 'iii-fold-turns'

/**
 * Whether finished turns fold. There is no setting for it: this turns it off
 * in one browser, without another build, should it hide something it must not.
 */
export function loadFoldTurns(): boolean {
  try {
    return localStorage.getItem(KEY) !== 'off'
  } catch {
    return true
  }
}
