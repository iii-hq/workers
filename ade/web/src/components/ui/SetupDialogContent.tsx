import type { ComponentProps } from 'react'
import { DialogContent } from './Dialog'

/**
 * First-run setup's sheet: as large as the window allows, the steps on the
 * left and the step on the right. Setup draws its own close button in its
 * own header, so the dialog's is off.
 */
export function SetupDialogContent(
  props: Omit<ComponentProps<typeof DialogContent>, 'className'>,
) {
  return (
    <DialogContent
      {...props}
      className="flex h-[min(660px,calc(100dvh-32px))] max-h-none w-[min(1260px,calc(100vw-32px))] max-w-none flex-row overflow-hidden rounded-xl bg-dialog-surface p-0 font-sans text-sm font-normal leading-normal tracking-normal text-ink shadow-floating [&>button:last-child]:hidden"
    />
  )
}
