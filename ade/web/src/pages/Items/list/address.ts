import type { WorkerSource } from '../api/queries'
import type { ItemKind, ItemRow } from '../types'

/** What the page has open; without a row it was never in the list. */
export interface OpenItem {
  worker: string
  id: string
  row?: ItemRow
  /** The `id` it had when it was opened, once it was moved. */
  openedAs?: string
  /** What was clicked: the way to the website when it can't be read here. */
  url?: string
}

/** One that was moved elsewhere has another `id`, but keeps its `ref`. */
export const isSame = (row: ItemRow, open: OpenItem | null) =>
  !!open &&
  (row.id === open.id ||
    // A `ref` counts on its own host only.
    (!!row.ref &&
      row.worker === open.worker &&
      row.host === open.row?.host &&
      row.ref === open.row.ref))

/**
 * Where a number stands in an address: GitLab's have `/-/`, GitHub's not. For
 * a worker that doesn't say itself what its addresses look like.
 */
const PATHS: readonly [RegExp, ItemKind][] = [
  [/^\/(.+?)\/-\/merge_requests\/(\d+)(?=\/|$)/, 'pull_request'],
  [/^\/(.+?)\/-\/(?:issues|work_items)\/(\d+)(?=\/|$)/, 'issue'],
  [/^\/([^/]+\/[^/]+)\/pull\/(\d+)(?=\/|$)/, 'pull_request'],
  [/^\/([^/]+\/[^/]+)\/issues\/(\d+)(?=\/|$)/, 'issue'],
]

const TICKET = /^([a-z][a-z0-9_]*)-0*[1-9]\d*$/i

/**
 * Jira's, as the harness reads them (`linked_items/recognise.rs`): `browse/`
 * and the key, below a path or not, and in its cloud a key chosen on a board.
 */
function ticketAt(url: URL): [scope: string, key: string] | null {
  const path = url.pathname.split('/').filter(Boolean)
  const [page, last = ''] = path.slice(-2)
  const cloud = url.hostname.endsWith('.atlassian.net')
  const keys =
    page === 'browse' && !path.includes('repos')
      ? [last]
      : cloud
        ? [
            path[0] === 'jira' && page === 'issues' ? last : '',
            url.searchParams.get('selectedIssue') ?? '',
          ]
        : []
  const key = keys.find((one) => TICKET.test(one))
  const project = key && TICKET.exec(key)?.[1]
  if (!key || !project) return null
  const below = page === 'browse' ? path.slice(0, -2) : []
  return [[...below, project].join('/'), key]
}

/** A worker's own `/{scope}/changes/{key}`, read from the start of a path. */
function readPath(path: string, pathname: string) {
  const parts = path.split(/(\{scope\}|\{key\})/)
  const names = parts.filter((_, index) => index % 2)
  // One that names the same twice is no path.
  if (new Set(names).size < names.length) return null
  const pattern = parts.map((part) =>
    part === '{scope}'
      ? '(?<scope>.+?)'
      : part === '{key}'
        ? // `issues/new` is none.
          '(?<key>[^/]*\\d)'
        : part.replace(/[\\^$.*+?()[\]{}|]/g, '\\$&'),
  )
  const found = new RegExp(`^${pattern.join('')}(?=/|$)`).exec(pathname)
  const key = found?.groups?.key
  const scope = found?.groups?.scope ?? (key && /^(.+)-\d+$/.exec(key)?.[1])
  return found && key && scope ? { all: found[0], scope, key } : null
}

/**
 * The item an address means, when somebody is signed in at its host. `isWhole`:
 * only the item itself, not a page or a file in it.
 */
export function itemAt(
  text: string,
  sources: readonly WorkerSource[],
  isWhole = false,
): OpenItem | null {
  if (!URL.canParse(text.trim())) return null
  const url = new URL(text.trim())
  const source = sources.find(
    ({ host, problem }) => host.toLowerCase() === url.host && !problem,
  )
  if (!source) return null
  const at = (kind: ItemKind, scope: string, key: string): OpenItem => ({
    worker: source.worker,
    id: `${kind}:${url.host}/${scope}#${key}`.toLowerCase(),
  })
  const isEnough = (read: string) =>
    !isWhole || /^\/?$/.test(url.pathname.slice(read.length))
  for (const kind of source.kinds)
    for (const path of source.paths?.[kind] ?? []) {
      const own = readPath(path, url.pathname)
      if (own && isEnough(own.all)) return at(kind, own.scope, own.key)
    }
  for (const [path, kind] of PATHS) {
    if (!source.kinds.includes(kind) || source.paths?.[kind]) continue
    const known = path.exec(url.pathname)
    if (known && isEnough(known[0])) return at(kind, known[1], known[2])
  }
  const ticket =
    source.kinds.includes('issue') && !source.paths?.issue
      ? ticketAt(url)
      : null
  return ticket && at('issue', ...ticket)
}
