/** Light and dark of a tab: a menu with the tab's own choice checked, the same for every viewer. */

import { iii, type NodeRef } from '@iii-dev/native-ui'
import { APPEARANCES, type Appearance, browser } from '../api'
import { refresh } from '../state'

export const APPEARANCE_LABELS: Record<Appearance, string> = { system: 'System', light: 'Light', dark: 'Dark' }

const ICONS: Record<Appearance, string> = { system: 'monitor', light: 'sun', dark: 'moon' }

export async function pickAppearance(id: string, current: Appearance, anchor: NodeRef | undefined): Promise<void> {
  const choice = await iii.ui.actionMenu(anchor ?? null, {
    title: 'Appearance',
    subtitle: 'A page with a switch of its own doesn’t follow.',
    actions: APPEARANCES.map((a) => ({ label: APPEARANCE_LABELS[a], icon: ICONS[a], checked: a === current })),
  })
  const picked = APPEARANCES[choice]
  // The checked one too: somebody else may have changed it, and this phone not have heard yet.
  if (!picked) return
  await browser.appearance(id, picked)
  void refresh()
}
