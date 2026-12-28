import type { WorkerSource } from '../api/queries'
import type { ItemKind, ItemRow } from '../types'

/** What the page has open; without a row it was never in the list. */
export interface OpenItem {
  worker: string
  id: string
  row?: ItemRow
  /** The `id` it had when it was opened, once it was moved. */
  openedAs?: string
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

/** Where a number stands in an address: GitLab's have `/-/`, GitHub's not. */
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

/** The item an address means, when somebody is signed in at its host. */
export function itemAt(
  text: string,
  sources: readonly WorkerSource[],
): OpenItem | null {
  if (!URL.canParse(text.trim())) return null
  const url = new URL(text.trim())
  const source = sources.find(
    ({ host, problem }) => host.toLowerCase() === url.host && !problem,
  )
  if (!source) return null
  for (const [path, kind] of PATHS) {
    const found = path.exec(url.pathname)
    if (!found || !source.kinds.includes(kind)) continue
    const [, scope, key] = found
    return {
      worker: source.worker,
      id: `${kind}:${url.host}/${scope}#${key}`.toLowerCase(),
    }
  }
  const ticket = source.kinds.includes('issue') ? ticketAt(url) : null
  return (
    ticket && {
      worker: source.worker,
      id: `issue:${url.host}/${ticket.join('#')}`.toLowerCase(),
    }
  )
}
