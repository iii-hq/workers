/**
 * Which window (browser tab of the console) this is. The id stays the same over
 * a reload and when a closed tab is opened again, and is new in a duplicated tab
 * and in a new window. Pages read it as `host.windowId`.
 *
 * It lives in sessionStorage, which a duplicate copies. So a window that goes
 * away marks its entry as left, and one that isn't marked belongs to a window
 * that may still be there. The window's layout has an entry of its own
 * (`lib/window-layout.ts`): a page opened alone has an id but no layout.
 */

import { newTabId } from '@/lib/workspace-tabs'

const ID_KEY = 'iii-window-id'
/** Where the id was before it had an entry of its own. */
const LAYOUT_KEY = 'iii-workspace-window'

interface Entry {
  windowId: string
  /** That page is gone, so the next one in this tab is the same window. */
  left?: boolean
}

function read(key: string): Entry | null {
  try {
    const entry = JSON.parse(sessionStorage.getItem(key) ?? 'null') as Entry
    return typeof entry?.windowId === 'string' ? entry : null
  } catch {
    return null
  }
}

export class WindowIdentity {
  readonly id: string

  constructor() {
    const before = read(ID_KEY) ?? read(LAYOUT_KEY)
    // A browser that drops a sleeping tab gives it no chance to say it left.
    const gone =
      before?.left ||
      (document as { wasDiscarded?: boolean }).wasDiscarded === true
    this.id =
      before && gone ? before.windowId : newTabId().replace(/^tab-/, 'window-')
    this.mark(false)
  }

  /** Say whether this page is gone. */
  mark(left: boolean): void {
    try {
      sessionStorage.setItem(
        ID_KEY,
        JSON.stringify({ windowId: this.id, left }),
      )
    } catch {
      // Storage blocked or full: the id lasts until the window reloads.
    }
  }
}

let ofThisPage: WindowIdentity | null = null

export function windowIdentity(): WindowIdentity {
  if (ofThisPage) return ofThisPage
  const identity = new WindowIdentity()
  window.addEventListener('pagehide', () => identity.mark(true))
  window.addEventListener('pageshow', (event) => {
    if (event.persisted) identity.mark(false)
  })
  ofThisPage = identity
  return identity
}

/** Test seam: the next call is another page load. */
export function resetWindowIdentityForTest(): void {
  ofThisPage = null
}
