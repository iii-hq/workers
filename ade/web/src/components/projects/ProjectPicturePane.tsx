import { useEffect, useRef, useState } from 'react'
import { useFileDrop } from '@/components/chat/use-file-drop'
import { Button } from '@/components/shadcn/button'
import { errText } from '@/lib/errors'
import { PICTURE_ACCEPT } from '@/lib/project-icon-picture'
import { cn } from '@/lib/utils'

/**
 * The picker's Picture tab: a file chosen with the button, dropped anywhere on
 * the pane, or pasted while the tab is open. All three take the same way.
 */
export function ProjectPicturePane({
  onPicture,
  read,
}: {
  readonly onPicture: (data: string) => void
  readonly read: (file: File) => Promise<string>
}) {
  const pane = useRef<HTMLDivElement>(null)
  const input = useRef<HTMLInputElement>(null)
  // Only the file picked last counts, however long an earlier one takes, and
  // none once the tab is left.
  const latest = useRef(0)
  useEffect(
    () => () => {
      latest.current += 1
    },
    [],
  )
  const [error, setError] = useState<string | null>(null)
  const pick = async (file: File) => {
    const mine = ++latest.current
    setError(null)
    try {
      const data = await read(file)
      if (mine === latest.current) onPicture(data)
    } catch (err) {
      if (mine === latest.current) setError(errText(err))
    }
  }
  const dragging = useFileDrop({
    anchorRef: pane,
    disabled: false,
    onFiles: ([file]) => void pick(file),
    // The focus is on the tab or a button, never in a field.
    pasteAnywhere: true,
  })
  return (
    <div
      ref={pane}
      data-dragging={dragging || undefined}
      className={cn(
        'flex min-h-40 flex-col items-center justify-center gap-2 rounded-lg border border-dashed border-border p-4 text-center',
        dragging && 'bg-surface-hover ring-3 ring-inset ring-ring/50',
      )}
    >
      <p className="text-sm">
        {dragging ? 'Let go to use it' : 'Drop or paste a picture here, or'}
      </p>
      <Button
        type="button"
        variant="secondary"
        onClick={() => input.current?.click()}
      >
        Choose a file
      </Button>
      <input
        ref={input}
        type="file"
        accept={PICTURE_ACCEPT}
        aria-label="Picture file"
        className="hidden"
        onChange={(event) => {
          const file = event.currentTarget.files?.[0]
          // The same file can be picked again after a mistake.
          event.currentTarget.value = ''
          if (file) void pick(file)
        }}
      />
      <p className="text-xs text-muted-foreground">
        PNG, JPEG, WebP or SVG. It is made small and kept with the project.
      </p>
      {error ? (
        <p role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
    </div>
  )
}
