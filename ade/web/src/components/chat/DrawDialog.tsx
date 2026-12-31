import {
  type DrawControls,
  type Drawing,
  DrawOnPicture,
} from '@iii-workers/draw'
import '@iii-workers/draw/styles.css'
import { useEffect, useRef, useState } from 'react'
import { DialogContent, DialogTitle } from '@/components/shadcn/dialog'
import { Button } from '@/components/ui/Button'
import { Dialog } from '@/components/ui/Dialog'
import { IconButton } from '@/components/ui/IconButton'
import { Input } from '@/components/ui/Input'
import { SegmentedControl } from '@/components/ui/ModeToggle'
import { Toolbar } from '@/components/ui/Toolbar'
import {
  drawnAttachment,
  forgetMarks,
  hasUnpaintedMarks,
  keepMarks,
  originalOf,
} from '@/lib/attachments/drawings'
import { splitOversized } from '@/lib/attachments/from-files'
import type { Attachment } from '@/types/chat'

const controls: DrawControls = {
  Button,
  IconButton,
  Input,
  SegmentedControl,
  Toolbar,
}

/** Pictures with a dialog open in this tab. */
const drawnOnNow = new WeakSet<File>()

export interface DrawDialogProps {
  attachment: Attachment & { file: File }
  /**
   * The dialog is over: with the chip to put in the old one's place, with
   * `null` when nothing was changed, or with why there is none. After a
   * failure the marks are there when the picture is opened again.
   */
  onDone(result: Attachment | null, failure?: string): void
}

/**
 * Drawing on a draft's picture. Closing it, whichever way, keeps the marks, and
 * it stays until they are on the picture: nothing can be sent meanwhile.
 */
export default function DrawDialog({ attachment, onDone }: DrawDialogProps) {
  const [picture] = useState(() => originalOf(attachment))
  const drawing = useRef<Drawing | null>(picture.drawing)
  const changed = useRef(hasUnpaintedMarks(attachment.file))
  const [painting, setPainting] = useState(false)
  const over = useRef(false)
  const frame = useRef<HTMLDivElement>(null)
  const mounted = useRef(false)
  // biome-ignore lint/correctness/useExhaustiveDependencies: once per dialog, whose key is the chip.
  useEffect(() => {
    // Two panes on one chat come back with the same marks: one dialog is it.
    if (drawnOnNow.has(attachment.file)) return onDone(null)
    drawnOnNow.add(attachment.file)
    mounted.current = true
    return () => {
      drawnOnNow.delete(attachment.file)
      mounted.current = false
    }
  }, [])

  // Without the composer there is no chip to change: the marks stay kept, and
  // the next composer with this picture opens the dialog again.
  const done = (result: Attachment | null, failure?: string) => {
    if (!mounted.current) return
    if (failure) keepMarks(attachment.file, drawing.current, false)
    else forgetMarks(attachment.file)
    onDone(result, failure)
  }

  const close = async () => {
    if (over.current) return
    over.current = true
    if (!changed.current) return done(null)
    setPainting(true)
    // Not on the page's body, where its keys would work again.
    frame.current?.focus()
    try {
      const drawn = await drawnAttachment(picture, drawing.current)
      if (splitOversized([drawn]).fit.length > 0) return done(drawn)
      done(
        null,
        `${attachment.name} would be too large with the marks on it. The picture is as it was.`,
      )
    } catch {
      done(
        null,
        `The marks could not be put on ${attachment.name}. The picture is as it was.`,
      )
    }
  }

  return (
    <Dialog open onOpenChange={(next) => !next && void close()}>
      <DialogContent
        aria-busy={painting}
        // The tools bring their own way out, in the same corner.
        showCloseButton={false}
        className="h-[85dvh] w-[calc(100vw-2rem)] max-w-none [--dialog-max-width:none]"
      >
        <DialogTitle className="sr-only">Draw on {attachment.name}</DialogTitle>
        <div ref={frame} tabIndex={-1} className="h-full outline-none">
          <div
            inert={painting}
            className={painting ? 'h-full opacity-60' : 'h-full'}
          >
            <DrawOnPicture
              controls={controls}
              picture={picture.original}
              drawing={picture.drawing}
              notes={false}
              onChange={(next) => {
                if (over.current) return
                changed.current = true
                drawing.current = next
                keepMarks(attachment.file, next, true)
              }}
              onClose={() => void close()}
            />
          </div>
        </div>
      </DialogContent>
    </Dialog>
  )
}
