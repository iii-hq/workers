/**
 * The host a picture's address leads to when that is not this page's own
 * origin; null when the browser would ask nobody else (a path on this
 * origin, `data:`, `blob:`, an address it can't parse).
 *
 * Asked of the parsed address, resolved as the browser resolves an `<img>`:
 * `//host`, `https:/host`, `\\host`, `HTTPS://` and `user:pw@host` all name
 * another host, whatever the text looks like. The host carries its port and
 * never the credentials; an international name reads as punycode.
 */
export function remotePictureHost(src: string): string | null {
  let url: URL
  try {
    url = new URL(src, document.baseURI)
  } catch {
    return null
  }
  // Only these schemes reach the network from an <img>.
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return null
  return url.origin === window.location.origin ? null : url.host
}
