/**
 * Which pull request or issue a web address names: the console's twin of the
 * harness's rules (`harness/src/linked_items/recognise.rs`), so a link in a
 * message is known the way `harness::link` would link it.
 */

export interface ItemAddress {
  kind: 'pull_request' | 'issue'
  /** The item's own page, without a files tab, a comment or a query. */
  page: string
}

const NUMBER = /^0*[1-9]\d*$/
const TICKET = /^[a-z][a-z0-9_]*-0*[1-9]\d*$/i

type Found = [kind: ItemAddress['kind'], path: string] | null

/** `group/…/project/-/merge_requests/12`, on any host and at any depth. */
function gitlab(path: string[]): Found {
  const dash = path.indexOf('-')
  if (dash < 2 || path[0] === 'groups') return null
  const project = path.slice(0, dash).join('/')
  const [page, ...rest] = path.slice(dash + 1)
  const id = page === 'issues' && rest[0] === 'incident' ? rest[1] : rest[0]
  if (!NUMBER.test(id ?? '')) return null
  if (page === 'merge_requests') {
    return ['pull_request', `/${project}/-/merge_requests/${id}`]
  }
  return page === 'issues' || page === 'work_items'
    ? ['issue', `/${project}/-/${page}/${id}`]
    : null
}

/** `projects/SHOP/repos/till/pull-requests/12` of a self-hosted Bitbucket. */
function bitbucketServer(path: string[]): Found {
  // The whole route: the path it is mounted below can have these words too.
  const at = path.findIndex(
    (part, i) =>
      /^(projects|users)$/.test(part) &&
      path[i + 2] === 'repos' &&
      path[i + 4] === 'pull-requests' &&
      NUMBER.test(path[i + 5] ?? ''),
  )
  return at < 0 ? null : ['pull_request', `/${path.slice(0, at + 6).join('/')}`]
}

function jira(host: string, path: string[], url: URL): Found {
  const [page, last] = path.slice(-2)
  if (page === 'browse' && TICKET.test(last) && !path.includes('repos')) {
    return ['issue', `/${path.slice(0, -1).join('/')}/${last.toUpperCase()}`]
  }
  if (!host.endsWith('.atlassian.net')) return null
  const listed = path[0] === 'jira' && page === 'issues' ? last : ''
  const key = [listed, url.searchParams.get('selectedIssue') ?? ''].find(
    (one) => TICKET.test(one),
  )
  return key ? ['issue', `/browse/${key.toUpperCase()}`] : null
}

/** Whether a host is a service's own or one named after it. */
const named = (host: string, service: string) =>
  host.split('.').includes(service)

/** `owner/name/page/7` on GitHub, Forgejo, Gitea and Bitbucket. */
function forge(host: string, path: string[]): Found {
  const [owner, name, page, id] = path
  if (!NUMBER.test(id ?? '')) return null
  const own = `/${owner}/${name}/${page}/${id}`
  const github = named(host, 'github') || host.endsWith('.ghe.com')
  if (page === 'pull' || page === 'pull-requests') return ['pull_request', own]
  // On GitHub that is the list of them.
  if (page === 'pulls') return github ? null : ['pull_request', own]
  const known =
    github ||
    host === 'codeberg.org' ||
    ['bitbucket', 'forgejo', 'gitea'].some((service) => named(host, service))
  return page === 'issues' && known ? ['issue', own] : null
}

function linear(host: string, path: string[]): Found {
  const [workspace, page, key] = path
  return host === 'linear.app' && page === 'issue' && TICKET.test(key ?? '')
    ? ['issue', `/${workspace}/issue/${key.toUpperCase()}`]
    : null
}

/** The pull request or issue an address names; null for any other page. */
export function readItemAddress(address: string): ItemAddress | null {
  if (!/^https?:\/\//i.test(address)) return null
  let url: URL
  try {
    url = new URL(address)
  } catch {
    return null
  }
  const path = url.pathname.split('/').filter(Boolean)
  const host = url.hostname
  const found =
    gitlab(path) ??
    linear(host, path) ??
    bitbucketServer(path) ??
    jira(host, path, url) ??
    forge(host, path)
  return found && { kind: found[0], page: `${url.origin}${found[1]}` }
}
