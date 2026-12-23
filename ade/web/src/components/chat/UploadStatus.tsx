import { Progress as ProgressPrimitive } from '@base-ui/react/progress'
import { ProgressIndicator, ProgressTrack } from '@/components/shadcn/progress'
import type { UploadProgress } from '@/types/chat'

/**
 * What a sent message is waiting on before its turn starts: its files going
 * to the store, then being read for the model. Sits under the bubble so the
 * message reads as sent and busy, never dropped. It fades in after a beat,
 * so a small file that lands at once never flashes it.
 */
export function UploadStatus({ upload }: { upload: UploadProgress }) {
  const reading = upload.phase === 'reading'
  const label = statusLabel(upload)
  // The store reports whole files only; the share for the file in flight
  // keeps the bar moving while it goes, rather than sitting at 0.
  const value = reading
    ? null
    : Math.min(100, ((upload.done + 0.4) / Math.max(upload.total, 1)) * 100)
  return (
    <div
      data-upload-status={upload.phase}
      className="upload-status flex w-48 max-w-full flex-col items-end gap-1.5"
    >
      <span role="status" className="thinking-shimmer font-sans text-xs">
        {label}
      </span>
      <ProgressPrimitive.Root
        value={value}
        aria-label={label}
        className="w-full"
      >
        <ProgressTrack className="h-0.5">
          <ProgressIndicator />
        </ProgressTrack>
      </ProgressPrimitive.Root>
    </div>
  )
}

function statusLabel({ phase, done, total }: UploadProgress): string {
  if (phase === 'reading') {
    return total === 1 ? 'Reading the file' : 'Reading the files'
  }
  if (total <= 1) return 'Uploading the file'
  return `Uploading file ${Math.min(done + 1, total)} of ${total}`
}
