import { lateCode } from '@/lib/late-code'
import type { TabScreen } from '@/lib/workspace-tabs'

/** What a chat can be shown without, each in a file of its own. The startup
 *  test (`startup-code.test.ts`) fails when one is imported directly. */
export const workersCode = lateCode(() => import('@/pages/Workers'))
export const tracesCode = lateCode(() => import('@/pages/TracesV2'))
export const settingsCode = lateCode(
  () => import('@/pages/Configuration/Overlay'),
)
export const setupWizardCode = lateCode(
  () => import('@/components/onboarding/OnboardingWizard'),
)

export function preloadScreen(screen: TabScreen | null): void {
  if (screen === 'workers') void workersCode.preload()
  else if (screen === 'traces') void tracesCode.preload()
}

/** For the controls that open settings: the pointer or the focus reaches them
 *  a moment before the press does. */
export const preloadSettingsProps = {
  onPointerEnter: () => void settingsCode.preload(),
  onFocus: () => void settingsCode.preload(),
}
