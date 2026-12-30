/**
 * Folders outside the chat's own, for the composer's `#` and `@` menus: a
 * query that is a path, `~/…` or `/…`, lists the folders there. It asks the
 * shell worker for the listing that the folder pickers show, so a folder they
 * don't reach isn't offered here either. What is picked is a reference: the
 * agent gets the path and reads there itself, with the permissions it has.
 */

import type { CallFn } from '@/lib/attachments/shared'
import type { FileHit } from '@/lib/file-search'
import { expandHome, homeOf } from '@/lib/project-index'
import {
  WORKSPACE_LIST_FUNCTION_ID,
  WORKSPACE_ROOTS_FUNCTION_ID,
} from '@/lib/working-dir'

/** `~`, `~/code`, `/srv`: maybe a place on the machine. */
export function isFolderPath(query: string): boolean {
  return query === '~' || query.startsWith('~/') || query.startsWith('/')
}

/**
 * Whether a listed folder still fits what is typed by now. The menu keeps the
 * last list until the next is here, and Enter must not take a row from it that
 * the person has typed past.
 */
export function fitsFolderPath(path: string, query: string): boolean {
  const [folder, typed] = [path.toLowerCase(), query.toLowerCase()]
  // Where home is, only the worker's answer knew.
  return typed.startsWith('~')
    ? folder.includes(typed.slice(1))
    : folder.startsWith(typed)
}

/**
 * The folders whose path starts with what is typed. A path that ends in `/`
 * names that folder, so it comes first, then the ones in it.
 */
export async function foldersAt(
  query: string,
  call: CallFn,
): Promise<FileHit[]> {
  let path = query.replace(/\/{2,}/g, '/')
  if (query.startsWith('~')) {
    const info = (await call(WORKSPACE_ROOTS_FUNCTION_ID, {})) as {
      roots?: string[]
    } | null
    path = expandHome(path, homeOf(info?.roots ?? []))
    if (path.startsWith('~')) return []
  }
  const slash = path.lastIndexOf('/')
  const name = path.slice(slash + 1).toLowerCase()
  const parent = path.slice(0, slash)
  const listing = (await call(WORKSPACE_LIST_FUNCTION_ID, {
    path: parent || '/',
    page_size: 1000,
  })) as { entries?: { name: string; kind: string }[] } | null
  const inside = (listing?.entries ?? [])
    .filter(
      (entry) =>
        entry.kind === 'dir' &&
        entry.name.toLowerCase().startsWith(name) &&
        entry.name.startsWith('.') === name.startsWith('.'),
    )
    .sort((a, b) => a.name.localeCompare(b.name))
    // Under its name here: `entry.path` is where a link leads.
    .map((entry) => `${parent}/${entry.name}/`)
  return (
    [...(name === '' && slash > 0 ? [path] : []), ...inside]
      // `#file(…)` ends at the first `)`.
      .filter((folder) => !folder.includes(')'))
      .map((folder) => ({ path: folder, kind: 'dir' as const }))
  )
}
