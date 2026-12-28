// From T3 Code (MIT), see ade/NOTICE.
import { Bookmark, Check, Plus } from '@iii-workers/icons'
import { useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import { Label } from '@/components/shadcn/label'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import type { WorkerSource } from '../api/queries'
import type { ItemKind } from '../types'
import { type SavedView, useSavedViews } from './use-saved-views'
import { sameView, type View, viewOfTheirs } from './view'
import { sourceName } from './words'

const LONGEST = 80

function nameError(name: string, views: readonly SavedView[], id?: string) {
  const wanted = name.trim().toLowerCase()
  if (!wanted) return 'Give this view a name.'
  return views.some(
    (view) => view.id !== id && view.name.toLowerCase() === wanted,
  )
    ? 'A view with this name is there already.'
    : null
}

/** Search, filters and order under a name. */
export function SavedViewsMenu({
  kind,
  view,
  sources,
  onApply,
}: {
  kind: ItemKind
  view: View
  /** Those of a service with filters saved over there are listed too. */
  sources: readonly WorkerSource[]
  onApply: (view: View) => void
}) {
  const { views, ready, busy, unread, undone, refresh, save, change, remove } =
    useSavedViews(kind)
  const [open, setOpen] = useState(false)
  const [pickedId, setPickedId] = useState<string | null>(null)
  const [editor, setEditor] = useState<{
    id?: string
    name: string
    /** Another one each time it is opened: an old save doesn't close it. */
    opened: object
  } | null>(null)
  const theirs = sources.flatMap((source) =>
    source.views?.length ? [{ source, views: source.views }] : [],
  )
  const isTheirs = (source: WorkerSource, id: string) =>
    view.theirs?.id === id &&
    view.source?.worker === source.worker &&
    view.source.id === source.id
  const inputId = useId()
  const errorId = useId()

  // The one that was picked stays picked while somebody changes it.
  const picked =
    views.find(({ id }) => id === pickedId) ??
    views.find((saved) => sameView(saved.view, view))
  const changed = picked !== undefined && !sameView(picked.view, view)
  const error = editor ? nameError(editor.name, views, editor.id) : null

  const saveName = async () => {
    if (!editor || error || busy) return
    const id = editor.id ?? crypto.randomUUID()
    const name = editor.name.trim()
    const isDone = await (editor.id
      ? change(id, { name })
      : save({ id, name, view }))
    if (!isDone) return
    setPickedId(id)
    setEditor((now) => (now?.opened === editor.opened ? null : now))
  }

  // Picking an entry closes the menu; what went wrong is said there.
  const inMenu = async (done: Promise<boolean>) => {
    if (!(await done)) setOpen(true)
  }

  return (
    <>
      <DropdownMenu
        open={open}
        onOpenChange={(next) => {
          setOpen(next)
          if (next) refresh()
        }}
      >
        <DropdownMenuTrigger asChild>
          <Button
            variant="secondary"
            aria-label={
              picked
                ? `Saved views: ${picked.name}${changed ? ', changed' : ''}`
                : `Saved views${view.theirs ? `: ${view.theirs.name}` : ''}`
            }
          >
            <Bookmark aria-hidden />
            <span dir="auto" className="max-w-32 truncate">
              {picked?.name ?? view.theirs?.name ?? 'Views'}
            </span>
            {changed ? <span title="Changed since it was saved">*</span> : null}
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="max-w-72">
          {views.map((saved) => (
            <DropdownMenuItem
              key={saved.id}
              onClick={() => {
                setPickedId(saved.id)
                onApply(saved.view)
              }}
            >
              {saved.id === picked?.id && !changed ? (
                <Check aria-hidden />
              ) : (
                <Bookmark aria-hidden />
              )}
              <span dir="auto" className="truncate">
                {saved.name}
              </span>
            </DropdownMenuItem>
          ))}
          {views.length > 0 ? <DropdownMenuSeparator /> : null}
          {theirs.map(({ source, views: all }) => (
            <DropdownMenuGroup key={`${source.worker}\n${source.id}`}>
              <DropdownMenuLabel>
                Saved in {sourceName(source, sources)}
              </DropdownMenuLabel>
              {all.map((one) => (
                <DropdownMenuItem
                  key={one.id}
                  onClick={() => {
                    setPickedId(null)
                    onApply(viewOfTheirs(kind, source, one, view))
                  }}
                >
                  {isTheirs(source, one.id) ? (
                    <Check aria-hidden />
                  ) : (
                    <Bookmark aria-hidden />
                  )}
                  <span dir="auto" className="truncate">
                    {one.name}
                  </span>
                </DropdownMenuItem>
              ))}
              <DropdownMenuSeparator />
            </DropdownMenuGroup>
          ))}
          <DropdownMenuItem
            disabled={!ready}
            onClick={() => setEditor({ name: '', opened: {} })}
          >
            <Plus aria-hidden />
            Save this view…
          </DropdownMenuItem>
          {picked ? (
            <>
              {changed ? (
                <DropdownMenuItem
                  onClick={() => void inMenu(change(picked.id, { view }))}
                >
                  Update “{picked.name}”
                </DropdownMenuItem>
              ) : null}
              <DropdownMenuItem
                onClick={() =>
                  setEditor({ id: picked.id, name: picked.name, opened: {} })
                }
              >
                Rename…
              </DropdownMenuItem>
              <DropdownMenuItem
                variant="destructive"
                onClick={() => void inMenu(remove(picked.id))}
              >
                Delete “{picked.name}”
              </DropdownMenuItem>
            </>
          ) : null}
          {(undone ?? unread) ? (
            <p role="alert" className="px-2 py-1 text-xs text-alert">
              {undone ?? unread}
            </p>
          ) : null}
        </DropdownMenuContent>
      </DropdownMenu>
      <Dialog
        open={editor !== null}
        onOpenChange={(open) => {
          if (!open) setEditor(null)
        }}
      >
        <DialogContent>
          <form
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault()
              void saveName()
            }}
          >
            <DialogHeader>
              <DialogTitle>
                {editor?.id ? 'Rename view' : 'Save view'}
              </DialogTitle>
              <DialogDescription>
                Keeps the search, the filters and the order.
              </DialogDescription>
            </DialogHeader>
            <div className="flex flex-col gap-2">
              <Label htmlFor={inputId}>Name</Label>
              <Input
                id={inputId}
                autoFocus
                value={editor?.name ?? ''}
                maxLength={LONGEST}
                placeholder="For example: waits for me"
                aria-invalid={Boolean(editor?.name && error)}
                aria-describedby={errorId}
                onChange={(event) =>
                  editor && setEditor({ ...editor, name: event.target.value })
                }
              />
              <p id={errorId} role="alert" className="text-xs text-alert">
                {undone ?? (editor?.name ? error : null)}
              </p>
            </div>
            <DialogFooter>
              <Button
                type="button"
                variant="secondary"
                onClick={() => setEditor(null)}
              >
                Cancel
              </Button>
              <Button type="submit" disabled={error !== null || busy}>
                Save
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </>
  )
}
