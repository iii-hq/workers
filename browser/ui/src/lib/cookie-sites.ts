/**
 * The sites of a cookie file, for a person to pick from before anything is
 * loaded. Nothing here shows or returns a cookie's value but `cookiesOf`.
 */

import type { BrowserCookie } from './browser'

export interface CookieSite {
  /** The host the cookies are grouped under; '' for cookies that name none. */
  site: string
  /** Every host of the group, for finding it by one of them. */
  hosts: string[]
  cookies: BrowserCookie[]
}

export interface CookieFileSites {
  sites: CookieSite[]
  /** Cookies that ran out already; a browser would drop them. */
  expired: number
}

function hostOf(cookie: BrowserCookie): string {
  return (cookie.domain ?? '').trim().toLowerCase().replace(/^\.+/, '')
}

/** Whether the subdomains get the cookie too. */
function isShared(cookie: BrowserCookie): boolean {
  return cookie.host_only === undefined
    ? (cookie.domain ?? '').trim().startsWith('.')
    : !cookie.host_only
}

/**
 * Group a file's cookies by site. A host goes under the widest domain the file
 * has a cookie for that its subdomains get: `accounts.example.com` under `example.com`.
 * No browser has such a cookie for a public suffix (`.co.uk`), but a file can
 * say anything: the row names its hosts, so nobody picks a stranger's unseen.
 */
export function cookieSites(cookies: BrowserCookie[], nowMs: number): CookieFileSites {
  const current = cookies.filter((c) => c.expires === undefined || c.expires * 1000 > nowMs)
  const shared = new Set(current.filter(isShared).map(hostOf))
  const siteOf = (host: string): string => {
    let site = host
    // An address has no parents.
    if (/^[\d.]+$|:/.test(host)) return site
    for (let dot = host.indexOf('.'); dot !== -1; dot = host.indexOf('.', dot + 1)) {
      const parent = host.slice(dot + 1)
      if (parent.includes('.') && shared.has(parent)) site = parent
    }
    return site
  }

  const bySite = new Map<string, CookieSite>()
  for (const cookie of current) {
    const host = hostOf(cookie)
    const site = siteOf(host)
    let group = bySite.get(site)
    if (!group) {
      group = { site, hosts: [], cookies: [] }
      bySite.set(site, group)
    }
    if (!group.hosts.includes(host)) group.hosts.push(host)
    group.cookies.push(cookie)
  }
  return {
    sites: [...bySite.values()].sort((a, b) => a.site.localeCompare(b.site)),
    expired: cookies.length - current.length,
  }
}

/** The sites with a host that contains what was typed. */
export function findSites(sites: CookieSite[], query: string): CookieSite[] {
  const words = query.trim().toLowerCase()
  return words === '' ? sites : sites.filter((s) => s.hosts.some((host) => host.includes(words)))
}

export function cookiesOf(sites: CookieSite[], picked: ReadonlySet<string>): BrowserCookie[] {
  return sites.filter((s) => picked.has(s.site)).flatMap((s) => s.cookies)
}

/** The hosts of a row that its name doesn't say: three, and how many more. */
export function otherHosts({ site, hosts }: CookieSite): string {
  const others = hosts.filter((host) => host !== site)
  const more = others.length > 3 ? ` and ${others.length - 3} more` : ''
  return others.slice(0, 3).join(', ') + more
}

/** What arrived, and of which sites the browser took not every cookie. */
export function loadedSentence(count: number, cookies: BrowserCookie[], refused: number[]): string {
  const said = `Loaded ${count} cookie${count === 1 ? '' : 's'}`
  if (refused.length === 0) return `${said}.`
  const bySite = new Map<string, number>()
  for (const place of refused) {
    const cookie = cookies[place]
    if (!cookie) continue
    const site = hostOf(cookie) || 'this page'
    bySite.set(site, (bySite.get(site) ?? 0) + 1)
  }
  const sites = [...bySite].map(([site, n]) => `${site} (${n})`)
  const more = sites.length > 3 ? ` and ${sites.length - 3} more` : ''
  return `${said}. The browser refused ${refused.length}: ${sites.slice(0, 3).join(', ')}${more}.`
}
