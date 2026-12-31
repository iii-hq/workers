/**
 * From T3 Code (apps/web/src/components/settings/SidebarRowLayoutRow.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: its own settings row, dialog and buttons. The editor loads
 * when the dialog opens: Settings comes with the console's first download. An
 * agent's arrangement can be undone or kept here.
 */
import { lazy, type RefObject, Suspense, useRef } from 'react'
import { AgentRows } from '@/components/AgentLookNotice'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/shadcn/dialog'
import { SettingsRow } from '@/components/ui/Settings'
import type { SidebarPointerSensor } from '@/lib/sidebar-pointer-sensor'
import { isDefaultSidebarRowLayout } from '@/lib/sidebar-row-layout'
import {
  resetSidebarRowLayout,
  useAgentRows,
  useSidebarRowLayout,
} from '@/lib/sidebar-row-layout-store'

// viewport: phone chrome — the dialog is as wide as a phone, or its own width.

/** In place of the editor, so the rest of the console goes on. `lazy` keeps the
 *  answer it got, so only a reload asks again. */
function EditorNotLoaded() {
  return (
    <div className="flex flex-col items-center gap-3 py-10">
      <p role="alert" className="text-sm text-alert">
        The editor could not be loaded.
      </p>
      <Button
        variant="outline"
        size="sm"
        onClick={() => window.location.reload()}
      >
        Reload the page
      </Button>
    </div>
  )
}

const SidebarRowLayoutEditor = lazy(() =>
  import('./SidebarRowLayoutEditor').then(
    (module) => ({ default: module.SidebarRowLayoutEditor }),
    () => ({ default: EditorNotLoaded }),
  ),
)

/** Settings › Appearance: what a chat's row in the sidebar shows, and where. */
export function SidebarRowLayoutRow({
  id,
}: {
  /** The row's anchor, for settings search. */
  id?: string
}) {
  const customizeRef = useRef<HTMLButtonElement>(null)
  const { rows } = useAgentRows()
  return (
    <>
      {rows ? (
        <li className="flex py-4 text-ink">
          <AgentRows
            className="flex-1"
            onAnswered={() => customizeRef.current?.focus()}
          />
        </li>
      ) : null}
      <CustomizeRow id={id} customizeRef={customizeRef} />
    </>
  )
}

function CustomizeRow({
  id,
  customizeRef,
}: {
  id?: string
  customizeRef: RefObject<HTMLButtonElement | null>
}) {
  const layout = useSidebarRowLayout()
  const { rows } = useAgentRows()
  // An agent can show iii's own arrangement over another one the person has.
  const isDefault = !rows && isDefaultSidebarRowLayout(layout)
  const doneRef = useRef<HTMLButtonElement>(null)
  const sensorRef = useRef<SidebarPointerSensor | null>(null)
  return (
    <SettingsRow
      id={id}
      label="Chat rows"
      description="Choose what each chat in the sidebar shows, and where."
      control={
        <Dialog
          onOpenChange={(open) => {
            // The editor stays mounted during the exit transition.
            if (!open) sensorRef.current?.cancel()
          }}
        >
          <DialogTrigger
            render={<Button ref={customizeRef} variant="outline" size="sm" />}
          >
            Customize
          </DialogTrigger>
          <DialogContent className="flex max-h-[calc(100dvh-2rem)] flex-col sm:max-w-3xl">
            <DialogHeader>
              <DialogTitle>Chat rows</DialogTitle>
              <DialogDescription>
                Choose what each chat in the sidebar shows, and where.
              </DialogDescription>
            </DialogHeader>
            {/* What is arranged here is still the agent's until one is pressed. */}
            <AgentRows onAnswered={() => doneRef.current?.focus()} />
            {/* Only the middle scrolls: Done and the close button stay. */}
            <div
              data-layout-scroll=""
              className="-mx-4 min-h-0 overflow-y-auto px-4 py-1"
            >
              <Suspense
                fallback={
                  <p className="py-10 text-center text-xs text-ink-faint">
                    Loading the editor…
                  </p>
                }
              >
                <SidebarRowLayoutEditor sensorRef={sensorRef} />
              </Suspense>
            </div>
            <DialogFooter>
              <Button
                variant="ghost"
                disabled={isDefault}
                onClick={() => {
                  resetSidebarRowLayout()
                  // Reset disables itself, which would drop focus out of the dialog.
                  doneRef.current?.focus()
                }}
              >
                Reset
              </Button>
              <DialogClose render={<Button ref={doneRef} />}>Done</DialogClose>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      }
      action={
        isDefault ? null : (
          <Button
            variant="quiet"
            size="sm"
            aria-label="Reset chat rows to default"
            onClick={() => {
              resetSidebarRowLayout()
              // This button goes with the layout it resets.
              customizeRef.current?.focus()
            }}
          >
            Reset
          </Button>
        )
      }
    />
  )
}
