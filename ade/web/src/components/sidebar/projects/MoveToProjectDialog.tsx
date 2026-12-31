/**
 * From T3 Code (apps/web/src/components/chat/ThreadWorkspaceDialog.tsx at
 * d211b7cfafa).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: choosing a project moves the chat at once. Its folder
 * stays the same unless the person asks to change it too.
 */
import { useRef, useState } from 'react'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import { ProjectIcon } from '@/components/projects/ProjectIcon'
import { Dialog } from '@/components/shadcn/dialog'
import { Checkbox } from '@/components/ui/Checkbox'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import { Pressable } from '@/components/ui/Pressable'
import { SearchField } from '@/components/ui/SearchField'
import { type ChatProject, NO_PROJECT, tildePath } from '@/lib/backend/projects'
import { undoButton } from '../UndoNotice'

/** As people type it: no capitals, no accents. */
const folded = (text: string) =>
  text
    .normalize('NFKD')
    .replace(/\p{Diacritic}/gu, '')
    .toLowerCase()

export function MoveToProjectDialog({
  open,
  onClose,
  projects,
  from,
  canChangeFolder,
  onMove,
}: {
  open: boolean
  onClose: () => void
  projects: readonly ChatProject[]
  /** Where the chat is now. */
  from: string
  canChangeFolder: boolean
  onMove: (to: string, withFolder: boolean) => Promise<{ error?: string }>
}) {
  const [search, setSearch] = useState('')
  const [checked, setChecked] = useState(false)
  const withFolder = canChangeFolder && checked
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  /* Done with the keyboard: it goes on from Undo, once the dialog is gone. */
  const toUndo = useRef(false)
  const field = useRef<HTMLInputElement>(null)
  /* The list stands still while the dialog closes. */
  const [start] = useState(from)
  const query = folded(search.trim())
  const offered = projects.flatMap((project) => {
    if (project.id === start) return []
    // A folder that matches is the one to show.
    const folder =
      query && !folded(project.name).includes(query)
        ? project.folders.find((path) =>
            // As it is shown, or as it is pasted.
            [tildePath(path), path].some((p) => folded(p).includes(query)),
          )
        : project.folders[0]
    return !query || folder || folded(project.name).includes(query)
      ? [{ project, folder: withFolder ? project.folders[0] : folder }]
      : []
  })
  const none = start !== NO_PROJECT && folded('No project').includes(query)
  const run = async (to: string, keyboard: boolean) => {
    setBusy(true)
    setError(null)
    const { error: failed } = await onMove(to, withFolder)
    setBusy(false)
    if (failed !== undefined) return setError(failed)
    toUndo.current = keyboard
    onClose()
  }
  const only =
    offered.length + (none ? 1 : 0) === 1
      ? (offered[0]?.project.id ?? NO_PROJECT)
      : undefined
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next && !busy) onClose()
      }}
    >
      <FormDialogContent
        className="flex max-h-[min(36rem,85dvh)] w-[min(28rem,calc(100vw-1.5rem))] [--dialog-max-width:28rem] flex-col"
        // A finger reads the list first; the keyboard would cover it.
        initialFocus={(by) => (by === 'touch' ? true : (field.current ?? true))}
        // Not earlier: the dialog holds the focus as long as it is there.
        finalFocus={() => (toUndo.current ? undoButton() : true)}
      >
        <div className="flex shrink-0 flex-col gap-4 px-6 pt-6 pb-3">
          <div className="flex flex-col gap-1.5 pr-8">
            <FormDialogTitle>Move to project</FormDialogTitle>
            <FormDialogDescription>
              {withFolder
                ? 'The chat goes on in the project’s folder.'
                : 'The chat goes on in the folder it is in.'}
            </FormDialogDescription>
          </div>
          <SearchField
            ref={field}
            placeholder="Search projects"
            autoComplete="off"
            value={search}
            onChange={(next) => {
              setSearch(next)
              setError(null)
            }}
            onKeyDown={(event) => {
              if (event.key !== 'Enter' || event.nativeEvent.isComposing) return
              event.preventDefault()
              if (query && only !== undefined && !busy) void run(only, true)
            }}
          />
          {canChangeFolder ? (
            <Checkbox
              checked={checked}
              disabled={busy}
              onChange={(event) => {
                setChecked(event.currentTarget.checked)
                setError(null)
              }}
              label={
                <>
                  Also work in the project’s folder
                  <span className="block text-xs text-ink-faint">
                    From the next message on. Opens the chat.
                  </span>
                </>
              }
            />
          ) : null}
          {error ? (
            <p role="alert" className="text-sm break-words text-destructive">
              {error}
            </p>
          ) : null}
        </div>
        <ul
          aria-label="Projects"
          className="flex min-h-0 flex-col overflow-y-auto px-4 pb-5"
        >
          {offered.map(({ project, folder }) => (
            <li key={project.id}>
              <Pressable
                disabled={busy}
                onClick={(event) => void run(project.id, event.detail === 0)}
                className={ROW}
              >
                <ProjectIcon project={project} />
                <span className="max-w-3/5 shrink-0 truncate">
                  {project.name}
                </span>
                {folder ? (
                  <span className="min-w-0 flex-1">
                    <MiddleTruncatePath
                      path={tildePath(folder)}
                      title={folder}
                      variant="meta"
                    />
                  </span>
                ) : null}
              </Pressable>
            </li>
          ))}
          {none ? (
            <li>
              <Pressable
                disabled={busy}
                onClick={(event) => void run(NO_PROJECT, event.detail === 0)}
                className={ROW}
              >
                <FolderGlyph />
                No project
              </Pressable>
            </li>
          ) : null}
          {offered.length === 0 && !none ? (
            <li role="status" className="px-2 py-2 text-sm text-ink-faint">
              {query ? 'No matching projects.' : 'There is no other project.'}
            </li>
          ) : null}
        </ul>
      </FormDialogContent>
    </Dialog>
  )
}

const ROW =
  'flex min-h-9 w-full items-center gap-2.5 rounded-md px-2 text-left text-sm hover:bg-surface-hover pointer-coarse:min-h-11'
