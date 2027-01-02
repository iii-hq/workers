/** An `http(s)://` address: the only kind that opens in a browser tab. */
export function isWebUrl(url: string): boolean {
  return /^https?:\/\//i.test(url)
}

/** Open a web page in a new tab. Returns whether it is one. */
export function openWebPage(url: string): boolean {
  if (!isWebUrl(url)) return false
  window.open(url, '_blank', 'noopener,noreferrer')
  return true
}
