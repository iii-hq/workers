import { Scale } from 'lucide-react'
import { ComposerPill } from '@/components/ui/ComposerPill'
import { requestOnboardingWizard } from '@/lib/onboarding/open'

/** The id the judge worker's UI registers its composer picker under. */
export const JUDGE_CONTROL_ID = 'judge-provider'

/**
 * The composer's Judge row while no judge is installed: the judge worker's
 * own picker only appears once its hub runs, so without this a new user has
 * no way to find a judge. It opens setup at the Judge step, which adds the
 * hub with the provider they pick.
 */
export function JudgeSetupPill({ disabled }: { disabled?: boolean }) {
  return (
    <ComposerPill
      onClick={() => requestOnboardingWizard('judge')}
      disabled={disabled}
      aria-label="Install a judge"
      title="No judge is installed. Install one"
    >
      <Scale aria-hidden className="size-4 shrink-0" />
      {/* Folds to the glyph in a tight composer row (`.composer-fold`). */}
      <span className="composer-fold-label truncate">Judge</span>
      <span className="composer-fold-label shrink-0 text-ink">Install</span>
    </ComposerPill>
  )
}
