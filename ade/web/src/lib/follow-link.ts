let following = false

/**
 * Keeps guards for unsaved work, the console's and any worker page's, quiet
 * while `followLink` runs. Call it once, before anything else listens:
 * Chromium runs `beforeunload` listeners in the order they were added, so
 * only the first can stop the others.
 */
export function keepPageOnFollowedLinks(): void {
  window.addEventListener(
    'beforeunload',
    (event) => {
      if (following) event.stopImmediatePropagation()
    },
    { capture: true },
  )
}

/**
 * Follow a link another program answers (`vscode://…`). The page stays, but
 * Chromium fires `beforeunload` for it all the same, inside this call.
 */
export function followLink(
  url: string,
  go: (url: string) => void = (to) => window.location.assign(to),
): void {
  following = true
  try {
    go(url)
  } finally {
    following = false
  }
}
