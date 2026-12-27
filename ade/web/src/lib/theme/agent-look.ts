import {
  deviceWantsMoreContrast,
  drawnContrast,
  readAppearance,
  writeAppearance,
} from '../appearance-prefs'
import { bootEngineId } from '../engine-storage'
import type { IiiClient } from '../iii-client'
import { guardPalette } from './guard'
import type { AgentChange } from './installation'
import { findTheme, isBuiltIn } from './library'
import type { Mode } from './palette'
import { OWN_LOOK } from './themes'

/**
 * Show what an agent set, if this window has its chat open. The window says so
 * first: only if the agent still waits for an answer does the look change, so
 * what the agent tells the person is what happened. The browser's other tabs
 * follow, as with a theme the person chooses.
 */
export async function showAgentLook(
  { id: change, session_id, theme_id }: AgentChange,
  mode: Mode,
  hasChat: (id: string) => boolean,
  client: Pick<IiiClient, 'call'>,
): Promise<void> {
  // Each ring brings the last change again.
  if (readAppearance().agentChange === change || !hasChat(session_id)) return
  const theme = findTheme(theme_id)
  if (!theme && theme_id !== OWN_LOOK) return
  const contrast = drawnContrast(
    readAppearance().contrast,
    deviceWantsMoreContrast(),
  )
  const adjusted = (['light', 'dark'] as const).flatMap((one) =>
    theme?.[one] ? guardPalette(one, theme[one].colors, contrast).adjusted : [],
  )
  const { ok } = await client.call<{ ok: boolean }>('ade::themes::shown', {
    change,
    adjusted: [...new Set(adjusted)],
    visible: !theme || theme[mode] !== undefined,
  })
  if (!ok) return
  writeAppearance({
    agentChange: change,
    agentLook: {
      id: theme_id,
      ...(theme && !isBuiltIn(theme_id) && { theme, engine: bootEngineId() }),
    },
  })
}
