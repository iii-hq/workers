/** Light and dark of a tab, in words, for the menu and the palette. */

import type { PageCommand } from '@iii-dev/console-ui'
import { APPEARANCES, type BrowserAppearance } from './browser'

export const APPEARANCE_LABELS: Record<BrowserAppearance, string> = {
  system: 'System',
  light: 'Light',
  dark: 'Dark',
}

/** A page is only told what is wanted; whether it follows is its own affair. */
export const APPEARANCE_HINT = 'A page with a switch of its own doesn’t follow.'

/** A palette row for each appearance, the tab's own one too: somebody else may
 * have changed it, and this page not have heard of that yet. */
export function appearanceCommands(choose: (appearance: BrowserAppearance) => void): PageCommand[] {
  return APPEARANCES.map((appearance) => ({
    id: `appearance-${appearance}`,
    title: `Appearance: ${APPEARANCE_LABELS[appearance]}`,
    detail: APPEARANCE_HINT,
    keywords: ['theme', 'mode', 'color', 'scheme', 'light', 'dark'],
    run: () => choose(appearance),
  }))
}
