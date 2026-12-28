import { PanelRight } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { DialogContent } from '@/components/shadcn/dialog'
import { useConfirm } from '@/components/ui/ConfirmDialog'
import { Dialog, DialogTitle } from '@/components/ui/Dialog'
import { closeFileWindow, useFileWindow } from '@/lib/file-window'
import {
  requestPanelOpen,
  subscribePanelOpen,
  subscribeScreenOpen,
} from '@/lib/panel-context'
import { ExtPage } from '@/pages/Ext'
import type { JsonValue } from '@/types/injectable-ui'

function filePath(context: JsonValue): string {
  return context !== null &&
    typeof context === 'object' &&
    !Array.isArray(context) &&
    typeof context.path === 'string'
    ? context.path
    : 'File'
}

/** A file link's window over the chat: the IDE page, on that file. */
export function FileWindowHost() {
  const current = useFileWindow()
  // The file stays drawn while the window fades out.
  const [shown, setShown] = useState(current)
  if (current !== null && current !== shown) setShown(current)
  const dirtyRef = useRef(false)
  const returnFocusRef = useRef(true)
  const { confirm, dialog: confirmDialog } = useConfirm()

  const setDirty = useCallback((dirty: boolean | string) => {
    dirtyRef.current = dirty !== false
  }, [])
  const requestClose = useCallback(
    async ({ returnFocus = true } = {}): Promise<boolean> => {
      if (
        dirtyRef.current &&
        !(await confirm({
          title: 'Close this window?',
          description: 'Unsaved work in it will be lost.',
          confirmLabel: 'Close and discard',
          cancelLabel: 'Keep working',
        }))
      )
        return false
      dirtyRef.current = false
      returnFocusRef.current = returnFocus
      closeFileWindow()
      return true
    },
    [confirm],
  )

  const openInPanel = async () => {
    if (shown === null || !(await requestClose({ returnFocus: false }))) return
    const { pageId, context } = shown.file
    requestPanelOpen({ pageId, context })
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
    return () => {
      offPanel()
      offScreen()
    }
  }, [open, requestClose])

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) void requestClose()
      }}
    >
      {/* At most 720px: the widest at which the IDE page keeps its sidebar
          closed over the editor. */}
      <DialogContent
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
              {filePath(shown.file.context)}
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
