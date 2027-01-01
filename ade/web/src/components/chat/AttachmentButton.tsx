import { Plus } from '@iii-workers/icons'
import { useRef } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import {
  attachmentsFromFiles,
  formatMegabytes,
  MAX_ATTACHMENT_BYTES,
} from '@/lib/attachments/from-files'
import type { Attachment } from '@/types/chat'

interface AttachmentButtonProps {
  onAttach: (attachments: Attachment[]) => void
  disabled?: boolean
}

/** The desktop toolbar's attach action, the square opposite send. */
export function AttachmentButton({
  onAttach,
  disabled,
}: AttachmentButtonProps) {
  const inputRef = useRef<HTMLInputElement>(null)

  const handlePick = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const files = Array.from(e.target.files ?? [])
    if (files.length === 0) return
    onAttach(await attachmentsFromFiles(files))
    /* allow re-picking the same file */
    e.target.value = ''
  }

  return (
    <span className="composer-action flex">
      <Tooltip>
        <TooltipTrigger
          render={
            <Button
              variant="secondary"
              size="icon"
              disabled={disabled}
              aria-label="attach files"
              onClick={() => inputRef.current?.click()}
            >
              <Plus className="size-4.5" aria-hidden />
            </Button>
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
    </span>
  )
}
