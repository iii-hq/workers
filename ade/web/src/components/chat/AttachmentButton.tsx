import { Plus } from '@iii-workers/icons'
import { useRef } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Pressable } from '@/components/ui/Pressable'
import {
  attachmentsFromFiles,
  formatMegabytes,
  MAX_ATTACHMENT_BYTES,
} from '@/lib/attachments/from-files'
import type { Attachment } from '@/types/chat'

// viewport: phone chrome — the one sm utility here tightens the 48px touch
// square to 32px where a pointer aims (see composer-chrome.ts).

interface AttachmentButtonProps {
  onAttach?: (attachments: Attachment[]) => void
  /** Takes the files at once and reads them itself, instead of `onAttach`. */
  onFiles?: (files: File[]) => void
  disabled?: boolean
}

/** The composer toolbar's attach action: a boxed square (hairline edge, the
 *  plus at full ink, matching the send button's box), phone-sized for touch
 *  and tightened at `sm`. */
export function AttachmentButton({
  onAttach,
  onFiles,
  disabled,
}: AttachmentButtonProps) {
  const inputRef = useRef<HTMLInputElement>(null)

  const handlePick = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const files = Array.from(e.target.files ?? [])
    if (files.length === 0) return
    if (onFiles) onFiles(files)
    else onAttach?.(await attachmentsFromFiles(files))
    /* allow re-picking the same file */
    e.target.value = ''
  }

  return (
    <>
      <Tooltip>
        <TooltipTrigger
          render={
            <Pressable
              disabled={disabled}
              aria-label="attach files"
              onClick={() => inputRef.current?.click()}
              className="inline-flex size-12 shrink-0 items-center justify-center rounded-lg border border-input p-1 text-ink shadow-xs hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-rule-focus focus-visible:outline-none disabled:pointer-events-none disabled:opacity-40 dark:bg-input/30 sm:size-8"
            >
              <Plus className="size-4 shrink-0" aria-hidden />
            </Pressable>
          }
        />
        <TooltipContent side="top">
          Attach files, up to {formatMegabytes(MAX_ATTACHMENT_BYTES)} each
        </TooltipContent>
      </Tooltip>
      <input
        ref={inputRef}
        type="file"
        multiple
        className="hidden"
        onChange={handlePick}
      />
    </>
  )
}
