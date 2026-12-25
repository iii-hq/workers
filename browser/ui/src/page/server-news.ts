/**
 * What happened to the server a page was loaded from, told by comparing the
 * programs on its port then and now.
 */

import type { RunningServer } from '../lib/running-servers'

export type ServerNews = 'gone' | 'back' | 'other'

/** The same project's server, started again. */
function sameServer(a: RunningServer, b: RunningServer): boolean {
  return !!a.name && a.name === b.name && a.folder === b.folder
}

/** `from` listened when the page was loaded, `now` does. Null while the page's
 * own server runs. */
export function serverNews(
  from: readonly RunningServer[],
  now: readonly RunningServer[],
): ServerNews | null {
  if (now.length === 0) return 'gone'
  // An id is one run of a program: a later one has another.
  if (now.some((server) => from.some((old) => old.id === server.id))) return null
  return now.some((server) => from.some((old) => sameServer(old, server))) ? 'back' : 'other'
}
