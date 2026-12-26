import type { ReactNode } from 'react'
import { Dialog, DialogContent, DialogTitle } from '@/components/shadcn/dialog'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'

const QUESTION = 'Which project is this chat for?'

/**
 * What the list stands in: a sheet on a phone, else a dialog. Neither hands
 * the caret back to what opened it; the composer gets it.
 */
export function AskProjectSurface({
  phone,
  closeLabel,
  children,
  ...surface
}: {
  phone: boolean
  open: boolean
  closeLabel: string
  onOpenChange: (open: boolean) => void
  onOpenChangeComplete: (open: boolean) => void
  children: ReactNode
}) {
  if (phone)
    return (
      <BottomSheet {...surface}>
        <BottomSheetContent
          heading={QUESTION}
          closeLabel={closeLabel}
          finalFocus={false}
          className="h-[min(36rem,calc(100dvh-1.5rem))]"
        >
          {children}
        </BottomSheetContent>
      </BottomSheet>
    )
  return (
    <Dialog {...surface}>
      <DialogContent
        variant="palette"
        showCloseButton={false}
        finalFocus={false}
      >
        <DialogTitle className="sr-only">{QUESTION}</DialogTitle>
        {children}
      </DialogContent>
    </Dialog>
  )
}
