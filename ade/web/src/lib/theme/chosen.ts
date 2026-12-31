import {
  type AgentLook,
  type AppearancePrefs,
  readAppearance,
  writeAppearance,
} from '../appearance-prefs'
import { bootEngineId } from '../engine-storage'
import { type ChosenThemes, chooseThemes, chosenTheme } from './colors'
import { saveTheme } from './installation'
import { type AddedTheme, findTheme, type NotKept } from './library'
import type { Mode } from './palette'
import { OWN_LOOK } from './themes'

/** What is painted for `mode`: an agent's look where it has colours for it,
 *  else what the person chose. No theme is iii's own look. */
export function onScreen(
  mode: Mode,
  prefs: AppearancePrefs,
): { id: string; theme?: AddedTheme; byAgent: boolean } {
  const look = prefs.agentLook
  if (look) {
    const theme = look.theme ?? findTheme(look.id)
    if (look.id === OWN_LOOK || theme?.[mode]) {
      return { id: look.id, theme, byAgent: true }
    }
  }
  const id = chosenTheme(mode)
  return { id, theme: findTheme(id), byAgent: false }
}

/** Counts what the person does in this tab for each mode. A choice may wait
 *  for the server, and by then the last thing they did counts. */
const latest: Record<Mode, number> = { light: 0, dark: 0 }
const MODES = ['light', 'dark'] as const

function count(ids: ChosenThemes): void {
  for (const mode of MODES) if (ids[mode]) latest[mode] += 1
}

/** The person's choice, for one mode or for both. An agent's look ends here,
 *  but for `newer`: one that came while they waited. */
export function choose(
  ids: ChosenThemes,
  newer: AgentLook | null = null,
): void {
  count(ids)
  chooseThemes(ids)
  writeAppearance({ agentLook: newer })
}

/**
 * Choose `ids` once `theme` is the person's: one an agent offers, or one that
 * was deleted meanwhile, is saved as theirs first, so that no agent changes it
 * any more. It still says who made it. Says why where that failed, and has chosen nothing then.
 *
 * What the person did since counts more, in this tab or in another. `kept` says
 * that it is the look on the screen: ended meanwhile, it isn't chosen.
 */
export async function chooseOffered(
  theme: AddedTheme,
  ids: ChosenThemes,
  kept = false,
): Promise<NotKept | null> {
  count(ids)
  const mine = { ...latest }
  const before = readAppearance()
  const chosen = { light: chosenTheme('light'), dark: chosenTheme('dark') }
  // Kept in another browser meanwhile, and maybe changed there: that one stays.
  const there = findTheme(theme.id)
  if (!there || there.offered) {
    const { offered: _, ...own } = theme
    const failed = await saveTheme(own)
    if (failed) return failed
  }
  const now = readAppearance()
  if (kept && !now.agentLook) return null
  const still = (mode: Mode) =>
    latest[mode] === mine[mode] && chosenTheme(mode) === chosen[mode]
      ? ids[mode]
      : undefined
  const [light, dark] = [still('light'), still('dark')]
  if (light || dark) {
    const isNewer = now.agentChange !== before.agentChange
    choose({ light, dark }, isNewer ? now.agentLook : null)
  }
  return null
}

/** Back to what the person had. */
export const undoAgentLook = (): void => {
  writeAppearance({ agentLook: null })
}

/** An added theme can only be kept where it is: on its own engine. */
export const canKeep = (look: AgentLook): boolean =>
  !look.theme || look.engine === bootEngineId()

/** Choose what an agent shows. Says why where that failed. */
export async function keepAgentLook(): Promise<NotKept | null> {
  const look = readAppearance().agentLook
  if (!look || !canKeep(look)) return null
  const theme = look.theme ?? findTheme(look.id)
  const has = (mode: Mode) => look.id === OWN_LOOK || theme?.[mode]
  const ids = {
    ...(has('light') && { light: look.id }),
    ...(has('dark') && { dark: look.id }),
  }
  if (look.theme) return chooseOffered(look.theme, ids, true)
  choose(ids)
  return null
}
