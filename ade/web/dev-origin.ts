import { isIP } from 'node:net'

/**
 * The dev server's `/ws` proxy is an unauthenticated engine client, as the
 * binary's is: a socket upgrade carrying a browser `Origin` passes only from a
 * page of this dev server reached directly, the binary's rule (an `http`
 * origin whose host and port match `Host`, on an IP address, `localhost` or a
 * name under it). Anything else, a foreign site or a page that re-pointed its
 * own name here, is refused before the proxy drops the header.
 */
export function directPageOrNoOrigin(
  origin: string | undefined,
  host: string | undefined,
): boolean {
  if (origin === undefined) return true
  if (host === undefined) return false
  let url: URL
  try {
    url = new URL(origin)
  } catch {
    return false
  }
  if (url.protocol !== 'http:') return false
  const name = url.hostname
    .replace(/^\[|\]$/g, '')
    .replace(/\.$/, '')
    .toLowerCase()
  const direct =
    name === 'localhost' || name.endsWith('.localhost') || isIP(name) !== 0
  return (
    direct && url.host.toLowerCase() === host.toLowerCase().replace(/:80$/, '')
  )
}
