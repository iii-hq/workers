/**
 * The folders of the engine's computer, for the field a path is typed into.
 * The IDE worker lists them (`shell::workspace::*`); it wants whole paths, so
 * `~/` is written out here.
 */
import { useEffect, useState } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import { expandHome, homeOf } from '@/lib/project-index'
import {
  errMsg,
  isInvalidWorkspace,
  WORKSPACE_LIST_FUNCTION_ID,
  WORKSPACE_ROOTS_FUNCTION_ID,
} from '@/lib/working-dir'
import type { FilesystemBrowseEntry } from './filesystem'
import { getAddProjectInitialQuery } from './operations'
import { isWindowsDrivePath, resolveProjectPathForDispatch } from './paths'

export interface HostFolders {
  readonly home: string | null
  readonly roots: readonly string[]
  /** `Win32` where paths start with a drive. */
  readonly platform: string
}

export const NO_FOLDERS: HostFolders = { home: null, roots: [], platform: '' }

let hostFolders: Promise<HostFolders> | null = null

export function loadHostFolders(): Promise<HostFolders> {
  hostFolders ??= getIiiClient()
    .then((client) =>
      client.call<{ roots?: unknown }>(WORKSPACE_ROOTS_FUNCTION_ID, {}),
    )
    .then((answer) => {
      const roots = Array.isArray(answer?.roots)
        ? answer.roots.filter(
            (root): root is string => typeof root === 'string',
          )
        : []
      return {
        roots,
        home: homeOf(roots) ?? (roots.includes('/root') ? '/root' : null),
        platform: roots.some(isWindowsDrivePath) ? 'Win32' : '',
      }
    })
    .catch(() => {
      // Asked again the next time.
      hostFolders = null
      return NO_FOLDERS
    })
  return hostFolders
}

/** Tests: ask again where the folders start. */
export function forgetHostFolders(): void {
  hostFolders = null
}

interface BrowseResult {
  /** The folder's own path, without a link on the way. */
  readonly parentPath: string
  readonly entries: readonly FilesystemBrowseEntry[]
}

type Listing =
  | { readonly ok: true; readonly result: BrowseResult }
  | { readonly ok: false; readonly error: string; readonly missing: boolean }

/** Where a folder field starts. Without a known home folder `~` leads nowhere, so
 *  it is a folder that is known then. */
export function startingFolder(
  base: string | null | undefined,
  { home, roots }: HostFolders,
): string {
  const wanted = getAddProjectInitialQuery(base)
  const known = roots.find((path) => path !== '/') ?? roots[0]
  if (home !== null || !wanted.startsWith('~') || !known) return wanted
  return getAddProjectInitialQuery(known)
}

/** `null`: it is a path of the home folder, and nobody knows where that is. */
export function hostPath(
  typed: string,
  cwd: string | null,
  host: HostFolders,
): string | null {
  const path = resolveProjectPathForDispatch(typed, cwd, host.platform)
  if (path !== '~' && !path.startsWith('~/')) return path
  if (host.home === null) return null
  return resolveProjectPathForDispatch(
    expandHome(path, host.home),
    null,
    host.platform,
  )
}

/** A listing stands for this long: folders change outside the console too. */
const FRESH_MS = 5_000
const listings = new Map<string, { at: number; listing: Promise<Listing> }>()

function listFolderAt(path: string): Promise<Listing> {
  const held = listings.get(path)
  if (held && Date.now() - held.at < FRESH_MS) return held.listing
  const listing = getIiiClient()
    .then((client) =>
      client.call<{
        path?: string
        entries?: { name: string; path: string; kind: string }[]
      }>(WORKSPACE_LIST_FUNCTION_ID, { path, page_size: 1000 }),
    )
    .then(
      (answer): Listing => ({
        ok: true,
        result: {
          parentPath: answer?.path ?? path,
          entries: (answer?.entries ?? [])
            .filter((entry) => entry.kind === 'dir' && entry.name !== '.git')
            .map((entry) => ({ name: entry.name, fullPath: entry.path }))
            .sort((a, b) => a.name.localeCompare(b.name)),
        },
      }),
      (error: unknown): Listing => {
        const message = errMsg(error)
        return {
          ok: false,
          error: message,
          missing: isInvalidWorkspace({
            ok: false,
            error: message,
            code: /\bS21[012]\b/.exec(JSON.stringify(error) ?? '')?.[0],
          }),
        }
      },
    )
  listings.set(path, { at: Date.now(), listing })
  return listing
}

export function forgetFolderListings(): void {
  listings.clear()
}

/** So that the next folder is there when the field names it. */
export async function prefetchBrowsePath(
  typed: string,
  cwd: string | null,
  host: HostFolders,
): Promise<void> {
  const path = hostPath(typed, cwd, host)
  if (path) await listFolderAt(path)
}

export interface FolderListing {
  readonly result: BrowseResult | null
  readonly isPending: boolean
  readonly error: string | null
  /** The folder isn't there: it can still be made. */
  readonly missing: boolean
}

const NO_LISTING: FolderListing = {
  result: null,
  isPending: false,
  error: null,
  missing: false,
}

/** The folder `typed` names, or nothing for null. */
export function useFolderListing(
  typed: string | null,
  cwd: string | null,
  host: HostFolders | null,
): FolderListing {
  const path =
    typed === null || host === null ? null : hostPath(typed, cwd, host)
  const [listed, setListed] = useState<{ path: string; listing: Listing }>()
  useEffect(() => {
    if (path === null) return
    let gone = false
    void listFolderAt(path).then((listing) => {
      if (!gone) setListed({ path, listing })
    })
    return () => {
      gone = true
    }
  }, [path])
  if (typed === null) return NO_LISTING
  if (host === null) return { ...NO_LISTING, isPending: true }
  if (path === null)
    return {
      ...NO_LISTING,
      error: 'The home folder isn’t known here. Start with / instead of ~/.',
    }
  if (listed?.path !== path) return { ...NO_LISTING, isPending: true }
  const { listing } = listed
  return listing.ok
    ? { ...NO_LISTING, result: listing.result }
    : { ...NO_LISTING, error: listing.error, missing: listing.missing }
}

/** Makes the folder and those above it. One that is there stays as it is. */
export async function makeFolder(path: string): Promise<void> {
  const client = await getIiiClient()
  const answer = await client.call<{ code?: string; message?: string }>(
    'shell::fs::mkdir',
    { path, parents: true },
  )
  if (answer?.code) throw new Error(answer.message ?? answer.code)
  forgetFolderListings()
}
