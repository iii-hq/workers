import { REDUCED_MOTION_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { useAppearance } from '@/lib/appearance-prefs'

/**
 * Panels open and close without an animation: the device asks for less
 * motion, or the person set the panel animation to off. Whoever waits for an
 * animation to end must not wait then, because it never runs.
 */
export function usePanelsAtOnce(): boolean {
  const [{ panelMs }] = useAppearance()
  const lessMotion = useMediaQuery(REDUCED_MOTION_QUERY)
  return lessMotion || panelMs === 0
}
