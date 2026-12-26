import { Layers, Traces } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { EmptyState } from '@/components/ui/EmptyState'
import { PageHeader, PageShell } from '@/components/ui/PageChrome'
import type { LateCode } from '@/lib/late-code'
import {
  onOnboardingWizardRequest,
  requestOnboardingWizard,
  type WizardStepId,
} from '@/lib/onboarding/open'
import {
  settingsCode,
  setupWizardCode,
  tracesCode,
  workersCode,
} from '@/lib/screen-code'
import type { ConfigurationOverlayProps } from '@/pages/Configuration/Overlay'
import type { TracesV2Props } from '@/pages/TracesV2'
import type { WorkersProps } from '@/pages/Workers'

const FAILED = 'Check that the ADE is running, then try again.'

/**
 * A pane whose page is still on its way: under the page's own header, so it
 * has its name and its ✕ from the start and nothing moves when the page is
 * here.
 */
function PendingPane({
  code,
  title,
  icon,
  onClose,
}: {
  code: LateCode<object>
  title: string
  icon: ReactNode
  onClose?: () => void
}) {
  return (
    <PageShell
      // `workers.css` sets the Workers header smaller, here too.
      data-pending-page={title.toLowerCase()}
      aria-label={title.toLowerCase()}
      aria-busy={!code.failed}
    >
      <PageHeader icon={icon} title={title} onClose={onClose} />
      {code.failed ? (
        <div
          role="alert"
          className="flex flex-1 items-center justify-center overflow-y-auto"
        >
          <EmptyState
            title={`${title} could not be loaded`}
            description={FAILED}
            action={{ label: 'Try again', onClick: code.retry }}
          />
        </div>
      ) : null}
    </PageShell>
  )
}

export function WorkersScreen(props: WorkersProps) {
  const code = workersCode.useCode()
  if (code.module) return <code.module.Workers {...props} />
  return (
    <PendingPane
      code={code}
      title="Workers"
      icon={<Layers />}
      onClose={props.onRequestClose}
    />
  )
}

export function TracesScreen(props: TracesV2Props) {
  const code = tracesCode.useCode()
  if (code.module) return <code.module.TracesV2 {...props} />
  return (
    <PendingPane
      code={code}
      title="Traces"
      icon={<Traces />}
      onClose={props.onRequestClose}
    />
  )
}

/** In place of a dialog whose code did not arrive. */
function FailedDialog({
  code,
  title,
  onClose,
}: {
  code: LateCode<object>
  title: string
  onClose: () => void
}) {
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <DialogContent role="alertdialog" showCloseButton={false}>
        <DialogTitle>{title}</DialogTitle>
        <DialogDescription>{FAILED}</DialogDescription>
        <DialogFooter>
          <Button variant="secondary" onClick={onClose}>
            Close
          </Button>
          <Button onClick={code.retry}>Try again</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/**
 * Settings open once their code is here: the dialog places the focus as it
 * opens, and an empty one over the whole window would look broken.
 */
export function SettingsScreen(props: ConfigurationOverlayProps) {
  const code = settingsCode.useCode()
  if (code.module) return <code.module.ConfigurationOverlay {...props} />
  if (!code.failed) return null
  return (
    <FailedDialog
      code={code}
      title="Settings could not be loaded"
      onClose={props.onClose}
    />
  )
}

/**
 * Loaded on every visit, since it also looks whether setup is due, but the
 * chat doesn't wait for it. Until then this answers for the wizard, so that
 * what offers setup sees that there is one: it keeps a request and hands it
 * on, unless trying again takes a reload. A failure only shows once somebody
 * asks for setup.
 */
export function SetupWizard() {
  const code = setupWizardCode.useCode()
  const [asked, setAsked] = useState<{ step?: WizardStepId } | null>(null)
  const loaded = code.module !== undefined
  useEffect(() => {
    if (!loaded) return onOnboardingWizardRequest((step) => setAsked({ step }))
    // The wizard's own effects ran before this one: it listens by now.
    if (asked) {
      requestOnboardingWizard(asked.step)
      // Unless somebody asked again meanwhile: that one is next.
      setAsked((current) => (current === asked ? null : current))
    }
  }, [loaded, asked])
  if (code.module) return <code.module.OnboardingWizardHost />
  if (!code.failed || !asked) return null
  return (
    <FailedDialog
      code={code}
      title="Setup could not be loaded"
      onClose={() => setAsked(null)}
    />
  )
}
