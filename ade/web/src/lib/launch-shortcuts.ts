/**
 * What a shortcut of the installed console asks for: the entries on its icon,
 * `shortcuts` in `public/manifest.webmanifest`. Each opens the console at
 * `./?open=<name>`. Any page can link there too, so a name only ever opens
 * something empty to write in.
 */
export const LAUNCH_SHORTCUTS = ['new-chat', 'search'] as const

export type LaunchShortcut = (typeof LAUNCH_SHORTCUTS)[number]

const PARAM = 'open'

/** The shortcut this page was opened by, once: a reload doesn't ask again. */
export function takeLaunchShortcut(): LaunchShortcut | null {
  const url = new URL(window.location.href)
  const name = url.searchParams.get(PARAM)
  if (name === null) return null
  url.searchParams.delete(PARAM)
  window.history.replaceState(window.history.state, '', url)
  return LAUNCH_SHORTCUTS.find((shortcut) => shortcut === name) ?? null
}
