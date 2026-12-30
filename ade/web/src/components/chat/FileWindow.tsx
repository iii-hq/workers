import { PanelRight } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { DialogContent } from '@/components/shadcn/dialog'
import { useConfirm } from '@/components/ui/ConfirmDialog'
import { Dialog, DialogTitle } from '@/components/ui/Dialog'
import {
  onComposerFocusRequest,
  requestComposerFocus,
} from '@/lib/composer-insert'
import {
  closeFileWindow,
  type FileWindow,
  reportFileWindow,
  useFileWindow,
} from '@/lib/file-window'
import {
  requestPanelOpen,
  subscribePanelOpen,
  subscribeScreenOpen,
} from '@/lib/panel-context'
import { ExtPage } from '@/pages/Ext'
import type { JsonValue } from '@/types/injectable-ui'

/** A double click on the link has its second click on the backdrop. */
const DOUBLE_CLICK_MS = 500

function filePath(context: JsonValue): { path: string; homePath?: string } {
  const { path, homePath } =
    context !== null && typeof context === 'object' && !Array.isArray(context)
      ? context
      : {}
  return {
    path: typeof path === 'string' ? path : 'File',
    ...(typeof homePath === 'string' ? { homePath } : {}),
  }
}

/** Whether the page shows the file of the link. Of one in the home folder only
 *  its worker knows the whole path. */
function isLinked(shows: JsonValue, link: JsonValue): boolean {
  const { path } = filePath(shows)
  const { path: linked, homePath } = filePath(link)
  return homePath === undefined
    ? path === linked
    : path.endsWith(homePath.slice(1))
}

/** The context that opens what the window shows; the link's own, which has the
 *  line, while that is still the linked file. */
function contextOnScreen({ file, shows }: FileWindow): JsonValue {
  return shows !== null && !isLinked(shows, file.context)
    ? shows
    : file.context
}

/** What the window is called. */
function nameOnScreen(window: FileWindow): string {
  const { path, homePath } = filePath(contextOnScreen(window))
  return homePath ?? path
}

/** A file link's window over the chat: the IDE page, on that file. */
export function FileWindowHost() {
  const current = useFileWindow()
  // The file stays drawn while the window fades out.
  const [shown, setShown] = useState(current)
  if (current !== null && current !== shown) setShown(current)
  const dirtyRef = useRef(false)
  const returnFocusRef = useRef(true)
  const questionRef = useRef<Promise<boolean> | null>(null)
  const popupRef = useRef<HTMLDivElement>(null)
  const [pressOutsideCloses, setPressOutsideCloses] = useState(false)
  const { confirm, dialog: confirmDialog } = useConfirm()

  const setDirty = useCallback((dirty: boolean | string) => {
    dirtyRef.current = dirty !== false
  }, [])
  const requestClose = useCallback(
    async ({ returnFocus = true } = {}): Promise<boolean> => {
      if (dirtyRef.current) {
        // Whoever asks while the question is open waits for the same answer.
        questionRef.current ??= confirm({
          title: 'Close this window?',
          description: 'Unsaved work in it will be lost.',
          confirmLabel: 'Close and discard',
          cancelLabel: 'Keep working',
          returnFocus: 'cancel',
        }).finally(() => {
          questionRef.current = null
        })
        if (!(await questionRef.current)) return false
      }
      dirtyRef.current = false
      returnFocusRef.current = returnFocus
      closeFileWindow()
      return true
    },
    [confirm],
  )

  const openInPanel = async () => {
    if (shown === null || !(await requestClose({ returnFocus: false }))) return
    requestPanelOpen({
      pageId: shown.file.pageId,
      context: contextOnScreen(shown),
    })
  }

  const open = current !== null
  const chatLeft = current?.chatLeft === true
  useEffect(() => {
    if (chatLeft) void requestClose()
  }, [chatLeft, requestClose])
  // What the page in the window opens beside the chat would land behind it.
  useEffect(() => {
    if (!open) return
    const giveWay = () => void requestClose({ returnFocus: false })
    const offPanel = subscribePanelOpen(giveWay)
    const offScreen = subscribeScreenOpen(giveWay)
    let gone = false
    // "Add to Chat": text went to the composer behind the window. By the next
    // frame that has the focus, and Enter would send; the window takes it
    // back until it is closed.
    const offFocus = onComposerFocusRequest(() => {
      window.requestAnimationFrame(async () => {
        if (gone) return
        if (questionRef.current === null) popupRef.current?.focus()
        if (await requestClose({ returnFocus: false })) requestComposerFocus()
      })
    })
    return () => {
      gone = true
      offPanel()
      offScreen()
      offFocus()
    }
  }, [open, requestClose])

  useEffect(() => {
    if (!open) return
    const timer = window.setTimeout(
      () => setPressOutsideCloses(true),
      DOUBLE_CLICK_MS,
    )
    return () => {
      window.clearTimeout(timer)
      setPressOutsideCloses(false)
    }
  }, [open])

  return (
    <Dialog
      open={open}
      disablePointerDismissal={!pressOutsideCloses}
      onOpenChange={(next) => {
        if (!next) void requestClose()
      }}
    >
      {/* At most 720px: the widest at which the IDE page keeps its sidebar
          closed over the editor. */}
      <DialogContent
        ref={popupRef}
        className="flex h-[min(85dvh,56rem)] flex-col overflow-hidden [--dialog-max-width:720px]"
        finalFocus={() => {
          // What opened beside the chat takes the focus itself.
          if (!returnFocusRef.current) return false
          const opener = shown?.opener
          return opener instanceof HTMLElement && opener.isConnected
            ? opener
            : true
        }}
      >
        {shown ? (
          <div className="-m-4 flex min-h-0 flex-1 flex-col">
            <DialogTitle className="sr-only">
              {nameOnScreen(shown)}
            </DialogTitle>
            <div className="flex h-11 shrink-0 items-center justify-end pr-11">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={() => void openInPanel()}
              >
                <PanelRight data-icon="inline-start" />
                Open in panel
              </Button>
            </div>
            {/* No conversationId: with it the page would take the chat's
                review summary over from the IDE beside the chat. */}
            <ExtPage
              key={shown.paneId}
              pageId={shown.file.pageId}
              paneId={shown.paneId}
              transient
              reportShown={reportFileWindow}
              panelContext={shown.file}
              workingDir={shown.workingDir}
              setDirty={setDirty}
            />
          </div>
        ) : null}
      </DialogContent>
      {confirmDialog}
    </Dialog>
  )
}
