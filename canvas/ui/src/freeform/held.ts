/**
 * What a board shows and what it holds until the person asks. Pure, so both
 * bundles use it: page.js for the embeds, freeform.js for the pictures.
 */

/** True when the bytes are in the address itself. */
export function isInline(url: string): boolean {
  try {
    const { protocol } = new URL(url)
    return protocol === 'data:' || protocol === 'blob:'
  } catch {
    return false
  }
}

/** A host as written in letters, digits, dots, dashes and underscores, or an
    IPv6 address, with its port. */
const PLAIN_HOST = /^([\w.-]+|\[[\da-f:.]+\])(:\d+)?$/

/** The host a web address points at; null for anything else, and for a host
    with another character in it. */
export function webHost(url: string): string | null {
  try {
    const { protocol, host } = new URL(url)
    const isWeb = protocol === 'https:' || protocol === 'http:'
    return isWeb && PLAIN_HOST.test(host) ? host : null
  } catch {
    return null
  }
}

/** Sites whose embed excalidraw writes as a page of its own, with a script of
    that site in it. Those open in a tab. */
const OPENS_IN_A_TAB = ['twitter.com', 'x.com', 'reddit.com', 'gist.github.com']

export function opensInATab(host: string): boolean {
  return OPENS_IN_A_TAB.some((site) => host === site || host.endsWith(`.${site}`))
}

/** A drawing for a picture that is not in the scene, with its host. */
export function heldPicture(url: string): string {
  const host = webHost(url) ?? 'another place'
  const size = Math.min(18, Math.floor(480 / host.length))
  const svg =
    '<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200" viewBox="0 0 300 200">' +
    '<rect x="1" y="1" width="298" height="198" rx="8" fill="#8881" stroke="#888" stroke-dasharray="6 4"/>' +
    '<g fill="#888" font-family="sans-serif" text-anchor="middle">' +
    '<text x="150" y="92" font-size="16">Picture not loaded</text>' +
    `<text x="150" y="122" font-size="${size}">${host}</text></g></svg>`
  return `data:image/svg+xml,${encodeURIComponent(svg)}`
}
