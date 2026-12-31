/**
 * A repository's address as it is pasted: which repository, which folder name.
 *
 * Taken from T3 Code (packages/shared/src/cloneUrl.ts, the `shared/definition.ts`
 * of its GitHub and GitLab packages and
 * packages/client-runtime/src/operations/projects.ts at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: what can be cloned, and why not, is the harness's to say. This reads an
 * address as it does: which repository, what its folder is called, and which
 * part of it is a login, which is not used.
 */
import { isExplicitRelativePath, isHostPath, isWindowsDrivePath } from './paths'

const SCP_LIKE_URL = /^(?:[^@/\s]+@)?(\[[^\]@/\s]+\]|[^:/\s[\]]+):(?!\/\/)(.+)$/

function isScpLikeCloneUrl(url: string): boolean {
  const trimmed = url.trim()
  return !isWindowsDrivePath(trimmed) && SCP_LIKE_URL.test(trimmed)
}

/**
 * Drops what a remote can carry as a login: an HTTP(S) URL's userinfo, any other URL's
 * password, and the query of URLs git does not reach over SSH. SSH URLs keep their user and
 * query, which git sends as part of the address and repository path; other URLs drop the user
 * too. Git's `<helper>::<address>` form is cleaned inside its address.
 */
function withoutRemoteUrlCredentials(url: string): string {
  const trimmed = url.trimStart()
  const helper = /^([a-z][a-z0-9+.-]*::)([\s\S]*)$/i.exec(trimmed)
  if (helper) return helper[1] + withoutRemoteUrlCredentials(helper[2])
  const parts = /^([a-z][a-z0-9+.-]*:\/\/)([^/]*)([\s\S]*)$/i.exec(trimmed)
  if (!parts) return trimmed
  const [, scheme = '', authority = '', path = ''] = parts
  // Userinfo may contain `@`, `#` and `?`; the last `@` before the first slash separates the host.
  const at = authority.lastIndexOf('@')
  const login = at === -1 ? undefined : authority.slice(0, at)
  const address = authority.slice(at + 1) + path
  // Git reaches these schemes over SSH (`get_protocol` in connect.c compares them exactly).
  const ssh =
    scheme === 'ssh://' || scheme === 'git+ssh://' || scheme === 'ssh+git://'
  if (!ssh) return `${scheme}${address.replace(/\?[^#]*/, '')}`
  const user = login?.split(':', 1)[0] ?? ''
  return `${scheme}${user ? `${user}@` : ''}${address}`
}

/**
 * Git sends SCP paths verbatim. For folder suggestions, a `?key=` after a slash, after the
 * first `.git` leaf, or as the first repository-page key (`ref`, `branch`, or `view`) starts
 * a pasted query, whose value may itself end in `.git`.
 */
function withoutScpQuery(path: string): string {
  const withoutSeparatedQuery = path.replace(/(?<=\/)\?[^/?=]+=.*$/, '')
  if (withoutSeparatedQuery !== path) return withoutSeparatedQuery
  const query =
    /^(.*?\.git\/*)\?[^/?=]+=/i.exec(path) ??
    /^(.*?[^/?])\?(?:ref|branch|view)=/.exec(path)
  return query ? query[1] : path.replace(/\?[^/]*\/*$/, '')
}

// The name of a GitHub Enterprise managed user has an underscore: `ada_acme`.
const REPOSITORY_SHORTHAND =
  /^[A-Za-z0-9](?:[A-Za-z0-9_-]{0,37}[A-Za-z0-9-])?\/[A-Za-z0-9._-]+(?:\.git)?$/

const GITHUB_REPOSITORY_PAGE_PATH =
  /^\/(?!(?:orgs|enterprises|settings|marketplace|sponsors|apps|topics|collections|users|pulls|issues)\/)([^/]+\/[^/]+)(?:\/?$|\/(?:tree|blob|blame|raw|pulls?|issues|commits?|compare|releases|tags|branches|actions|discussions|wiki)(?:\/|$))/u
const GITLAB_REPOSITORY_PAGE_PATH = /^\/(?!groups\/)([^/]+(?:\/[^/]+)+?)\/-\//u

function isGitHubHost(hostname: string): boolean {
  const host = hostname.toLowerCase()
  return (
    host === 'github.com' ||
    host.endsWith('.ghe.com') ||
    host.split('.').includes('github')
  )
}

/** These have a repository at `<owner>/<name>`, and its pages below that. */
const OWNER_AND_NAME = ['github.com', 'bitbucket.org', 'codeberg.org']

/** The repository of one of its pages: a file, a branch, a pull request. */
function repositoryUrlFromPage(value: string): string | null {
  // Copied without its `https://`: `github.com/acme/web`.
  const address = /^[a-z0-9][^/\s:@]*\.[^/\s:@]+\/[^/\s:@]+\/[^\s:@]+$/i.test(
    value,
  )
    ? `https://${value}`
    : value
  if (!/^https?:\/\//i.test(address) || !URL.canParse(address)) return null
  const url = new URL(address)
  const repository = OWNER_AND_NAME.includes(url.hostname.replace(/^www\./, ''))
    ? /^\/+([^/]+\/+[^/]+)/.exec(url.pathname)?.[1]?.replace(/\/+/, '/')
    : (isGitHubHost(url.hostname)
        ? GITHUB_REPOSITORY_PAGE_PATH
        : GITLAB_REPOSITORY_PAGE_PATH
      ).exec(url.pathname)?.[1]
  if (!repository) return null
  url.pathname = `/${repository}`
  url.search = ''
  url.hash = ''
  return url.href
}

export function normalizePastedCloneUrl(input: string): string {
  const trimmed = input.trim()
  if (REPOSITORY_SHORTHAND.test(trimmed)) {
    const path = trimmed.endsWith('.git') ? trimmed : `${trimmed}.git`
    return `https://github.com/${path}`
  }
  return repositoryUrlFromPage(trimmed) ?? trimmed
}

/** An `@` where the harness takes none: it would refuse the address. */
function hasLoginLeft(url: string): boolean {
  if (/^ssh:\/\//i.test(url)) return /@.*@/.test(url)
  if (url.includes('://')) return url.includes('@')
  return url.includes('@') && !/^[\w.+-]+@[^@:/\s]+:[^@]+$/.test(url)
}

/**
 * iii: the repository's address without the login that was pasted with it. A
 * page of a repository is reduced to the repository first: a file's path can
 * have an `@` of its own. `null`: there is one left where only a login has it,
 * and nobody can say where that ends.
 */
export function withoutPastedLogin(
  input: string,
): { url: string; loginRemoved: boolean } | null {
  const trimmed = input.trim()
  // `ada:key@host/acme/web`, copied without its `https://`.
  const bare = /^[^/\s@:]+:[^/\s@]*@([^/\s@:]+\/.+)$/.exec(trimmed)
  const address = bare ? `https://${bare[1]}` : trimmed
  const authority = /^[a-z][a-z0-9+.-]*:\/\/([^/]*)/i.exec(address)?.[1] ?? ''
  const login = authority.slice(0, Math.max(0, authority.lastIndexOf('@')))
  const loginRemoved =
    bare !== null ||
    (/^ssh:/i.test(address) ? login.includes(':') : login.length > 0)
  const withoutLogin = withoutRemoteUrlCredentials(address)
  const url = repositoryUrlFromPage(withoutLogin) ?? withoutLogin
  return hasLoginLeft(url) ? null : { url, loginRemoved }
}

/** A host as it is compared: the web and SSH can have a word in front. */
const plainHost = (host: string) =>
  host.toLowerCase().replace(/^(?:www|(?:alt)?ssh)\./, '')

/** Whose repositories are at the hosts everybody uses; the service itself first. */
const PUBLIC_HOSTS: Record<string, readonly string[]> = {
  'github.com': ['github'],
  'gitlab.com': ['gitlab'],
  'bitbucket.org': ['bitbucket'],
  'codeberg.org': ['codeberg', 'forgejo', 'gitea'],
}

/**
 * Whether `source` has repositories at `host`. Many services run at a host of
 * the person's own, so without knowing it only another service's is refused.
 */
function isHostOf(
  source: string,
  host: string,
  hosts: readonly string[],
  /** Over SSH a service can have another name than on the web. */
  onTheWeb: boolean,
): boolean {
  if (hosts.includes(host)) return true
  if (Object.hasOwn(PUBLIC_HOSTS, host))
    return hosts.length === 0 && PUBLIC_HOSTS[host].includes(source)
  return hosts.length === 0 ? source !== 'github' : !onTheWeb
}

/**
 * iii: `acme/web` of an address, for a service that is asked by that name.
 * What isn't an address is taken as it is; `null` for one that is no
 * repository of this service. `hosts`: where its repositories are, if known.
 */
export function repositoryNameIn(
  source: string,
  input: string,
  hosts: readonly string[] = [],
): string | null {
  const cleaned = withoutPastedLogin(input)
  if (cleaned === null) return null
  const { url } = cleaned
  const known = hosts.map(plainHost)
  const [, givenHost, path] =
    /^[a-z][a-z0-9+.-]*:\/\/(?:[^/@]*@)?([^/:]+)(?::\d+)?\/(.+)$/i.exec(url) ??
    /^(?:[^@/\s]+@)?([^:/\s]+\.[^:/\s]+):(?!\/\/)(.+)$/.exec(url) ??
    /^([^/\s]+\.[^/\s]+)\/([^/\s]+\/.+)$/.exec(url) ??
    []
  if (!givenHost) return /[:@]/.test(url) ? null : url
  const host = plainHost(givenHost)
  const onTheWeb = !/^ssh:|^[^/]+@|^[^/]+:(?!\/\/)/i.test(url)
  if (!isHostOf(source, host, known, onTheWeb)) {
    // `acme.io/platform/web` can be a group with a dot and one below it.
    const isPath =
      source === 'gitlab' &&
      known.length > 0 &&
      !/[:@]/.test(url) &&
      !Object.hasOwn(PUBLIC_HOSTS, host)
    return isPath ? url : null
  }
  const name = path
    .split(/[?#]/, 1)[0]
    .split('/')
    .filter(Boolean)
    .join('/')
    .replace(/\.git$/i, '')
  return name.includes('/') ? name : null
}

/** iii: where everybody has their repositories of `source`, if there is such a host. */
export function publicHostOf(source: string): string | null {
  const known = Object.entries(PUBLIC_HOSTS).find(
    ([, [service]]) => service === source,
  )
  return known ? known[0] : null
}

/**
 * iii: the address of what was typed for a service nobody can be asked about:
 * `acme/web` at its public host, or an address as it is. `null` when it is no
 * whole name, or no repository of this service.
 */
export function repositoryAddress(
  source: string,
  input: string,
): string | null {
  const host = publicHostOf(source)
  const url = withoutPastedLogin(input)?.url
  const name = repositoryNameIn(source, input)
  if (host === null || url === undefined || name === null) return null
  if (name !== url) {
    // It says itself where it is, which can be a server of the person's own.
    if (/[:@]/.test(url)) return url
    // Without `https://` only the public host is one for sure: `acme.io/a/web`
    // can be a server, or a group with a dot.
    return plainHost(url.split('/', 1)[0]) === host ? `https://${url}` : null
  }
  // `example.com/acme` and `/srv/web` are no names: the whole address tells.
  // A group with a dot in its name takes its whole address too.
  if (/^\/|^[^/]*\./.test(name)) return null
  const parts = name
    .replace(/\.git\/*$/i, '')
    .split('/')
    .filter(Boolean)
  const whole =
    // Only GitLab has groups in groups.
    (source === 'gitlab' ? parts.length >= 2 : parts.length === 2) &&
    parts.every((part) => /^(?!\.{1,2}$)[\w.-]+$/.test(part))
  return whole ? `https://${host}/${parts.join('/')}.git` : null
}

/**
 * iii: what a service is searched for: words or `acme/web`, not addresses.
 * `null` when there is nothing of that kind to look for.
 */
export function repositorySearchText(
  source: string,
  input: string,
  hosts: readonly string[] = [],
): string | null {
  // Half an address is still being typed.
  if (/[:@]/.test(input) && !/^\s*(?:https?:\/\/|ssh:\/\/|git@)/i.test(input))
    return null
  const name = repositoryNameIn(source, input, hosts)
  return name !== null && /^[\p{L}\p{N}_.][\p{L}\p{N}\s_./-]*$/u.test(name)
    ? name
    : null
}

export function getCloneDirectoryName(
  repositoryOrRemoteUrl: string | null | undefined,
): string {
  const trimmed = (repositoryOrRemoteUrl ?? '').trim()
  // Local paths keep both delimiters. SSH remotes keep a literal # in the repository path.
  const isLocalPath =
    !trimmed.includes('://') &&
    (isHostPath(trimmed) || isExplicitRelativePath(trimmed))
  const withoutQuery = isLocalPath
    ? trimmed
    : isScpLikeCloneUrl(trimmed)
      ? withoutScpQuery(trimmed)
      : trimmed.split(trimmed.startsWith('ssh://') ? '?' : /[?#]/, 1)[0]
  const schemeIndex = withoutQuery.indexOf('://')
  const hasHost =
    (schemeIndex >= 0 && !/^file:\/\/\//i.test(withoutQuery)) ||
    /^[^/\\:]+@[^/\\:]+:/.test(withoutQuery)
  const pathPart =
    schemeIndex >= 0
      ? withoutQuery.slice(schemeIndex + '://'.length)
      : withoutQuery
  const segments = pathPart
    .split(/[/\\:]+/)
    .filter((segment) => segment.trim().length > 0)
  if (hasHost && segments.length < 2) return ''
  const lastSegment = segments.at(-1)?.trim() ?? ''
  if (hasHost && segments.length === 2 && /^\d+$/.test(lastSegment)) return ''
  const name = lastSegment.endsWith('.git')
    ? lastSegment.slice(0, -'.git'.length)
    : lastSegment
  return name === '.' || name === '..' ? '' : name
}

/** The folder of a clone, as the harness calls it: never a hidden one. */
export function projectFolderName(url: string): string {
  return getCloneDirectoryName(url).replace(/^[.\s]+/, '') || 'repository'
}
