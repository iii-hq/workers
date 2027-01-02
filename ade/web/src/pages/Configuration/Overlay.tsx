import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { Configuration, type ConfigurationProps } from '@/pages/Configuration'

export type ConfigurationOverlayProps = ConfigurationProps & {
  onClose: () => void
}

/**
 * Console settings in one modal over the workspace — never a tab screen (the
 * tab model rejects it; `screenForView` maps the route to null). The workspace
 * stays mounted underneath, so closing restores the panes exactly as they
 * were. Deep-linkable via `#/configuration` and its worker sub-routes.
 */
export function ConfigurationOverlay({
  hasWorkspace,
  theme,
  onThemeChange,
  onDirtyChange,
  tryNavigate,
  onClose,
}: ConfigurationOverlayProps) {
  return (
    <Dialog
      open
      // A full-page sheet has no "outside": a press on a worker form's
      // portaled popup (a select's list, a menu) must not close settings.
      // Back and Escape are the ways out.
      disablePointerDismissal
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <DialogContent
        variant="page"
        showCloseButton={false}
        initialFocus={() =>
          document.querySelector<HTMLElement>('[data-settings-focus-root]') ??
          true
        }
      >
        <DialogTitle className="sr-only">Settings</DialogTitle>
        <DialogDescription className="sr-only">
          Configure the ADE and registered workers.
        </DialogDescription>
        <Configuration
          hasWorkspace={hasWorkspace}
          theme={theme}
          onThemeChange={onThemeChange}
          onDirtyChange={onDirtyChange}
          tryNavigate={tryNavigate}
          onClose={onClose}
        />
      </DialogContent>
    </Dialog>
  )
}
