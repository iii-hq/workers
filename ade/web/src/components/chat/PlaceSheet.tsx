import { Check, ChevronRight, Copy } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { ProjectDot } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import { IconButton } from '@/components/ui/IconButton'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import { Pressable } from '@/components/ui/Pressable'
import { type ProjectColor, tildePath } from '@/lib/backend/projects'
import { copyTextToClipboard } from '@/lib/clipboard'
import type { HarnessEntry } from '@/lib/harnesses'
import { ChatSheetBody, ChatSheetContent, ChatSheetHeader } from './ChatSheet'
import { DirectoryPicker, type WorktreePickerOptions } from './DirectoryPicker'
import { HarnessMark } from './HarnessMark'

/** How the folder changes; absent, the folder is only named. */
export interface PlaceFolderChange {
  onChange: (dir: string) => void
  disabled?: boolean
  /** Why the folder in use no longer works. */
  error?: string | null
  defaultDir?: string | null
  worktrees?: WorktreePickerOptions
  noProject?: { selected: boolean; onSelect: () => void }
}

export interface PlaceSheetProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** `null`: in no project. Absent: this engine has no projects. */
  project?: { name: string; color?: ProjectColor } | null
  /** Edits the project, or puts the chat in one when it has none. */
  onProject?: () => void
  folder: string | null
  folderChange?: PlaceFolderChange
  /** `null` outside a repository, and while it is read. */
  branch: string | null
  /** The repository worker's own branch and worktree control, beside the name. */
  branchControl?: ReactNode
  harness: HarnessEntry | null
  /** The harness picker, while the chat may still change harness. */
  harnessControl?: ReactNode
  /** The agent profile's name. */
  agent?: string | null
  onAgent?: () => void
  /** When the conversation compacts itself ("At the model's limit"). */
  compacts?: string | null
  onCompacts?: () => void
  /** Conversation details: name, description, everything else. */
  onDetails?: () => void
}

/**
 * Where a chat runs: its project, folder, branch and harness, each with the
 * one thing that can be done about it. The composer's tray shows these for a
 * new chat; once the chat started they are here, behind its title. A sheet
 * on a phone, a dialog with a pointer.
 */
export function PlaceSheet({
  open,
  onOpenChange,
  project,
  onProject,
  folder,
  folderChange,
  branch,
  branchControl,
  harness,
  harnessControl,
  agent,
  onAgent,
  compacts,
  onCompacts,
  onDetails,
}: PlaceSheetProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <ChatSheetContent>
        <ChatSheetHeader title="Where this chat runs" />
        <ChatSheetBody>
          <div className="flex flex-col divide-y divide-edge">
            <dl className="flex flex-col divide-y divide-edge">
              {project !== undefined ? (
                <PlaceRow
                  label="Project"
                  action={
                    onProject ? (
                      <RowAction
                        onClick={onProject}
                        label={project ? 'Edit project' : 'Choose a project'}
                      >
                        {project ? 'Edit…' : 'Choose…'}
                      </RowAction>
                    ) : null
                  }
                >
                  {project?.color ? <ProjectDot color={project.color} /> : null}
                  <span className="min-w-0 truncate">
                    {project ? project.name : 'No project'}
                  </span>
                </PlaceRow>
              ) : null}
              <PlaceRow
                label="Folder"
                action={
                  <>
                    {folder ? (
                      <CopyButton label="Copy folder path" text={folder} />
                    ) : null}
                    {folderChange ? (
                      <DirectoryPicker
                        value={folder}
                        color={project?.color}
                        onChange={folderChange.onChange}
                        disabled={folderChange.disabled}
                        externalError={folderChange.error}
                        defaultDir={folderChange.defaultDir}
                        worktrees={folderChange.worktrees}
                        noProject={folderChange.noProject}
                        triggerAppearance="action"
                      />
                    ) : null}
                  </>
                }
              >
                {folder ? (
                  <span className="flex min-w-0 flex-1 font-mono text-sm">
                    <MiddleTruncatePath
                      path={tildePath(folder)}
                      title={folder}
                      className="min-w-0 flex-1"
                    />
                  </span>
                ) : (
                  'No folder'
                )}
              </PlaceRow>
              {branch || branchControl ? (
                <PlaceRow
                  label="Branch"
                  action={
                    branch ? (
                      <CopyButton label="Copy branch name" text={branch} />
                    ) : null
                  }
                >
                  {/* A worker's control names the branch itself; one that
                      draws nothing leaves the plain name. */}
                  <span className="peer min-w-0 empty:hidden">
                    {branchControl}
                  </span>
                  <span className="min-w-0 truncate font-mono text-sm peer-not-empty:hidden">
                    {branch}
                  </span>
                </PlaceRow>
              ) : null}
              {harness ? (
                <PlaceRow label="Harness">
                  {harnessControl ?? (
                    <>
                      <HarnessMark harness={harness} />
                      <span className="min-w-0 truncate">{harness.name}</span>
                    </>
                  )}
                </PlaceRow>
              ) : null}
              {agent ? (
                <PlaceRow
                  label="Agent"
                  action={
                    onAgent ? (
                      <RowAction onClick={onAgent} label={`Open ${agent}`}>
                        Open
                      </RowAction>
                    ) : null
                  }
                >
                  <span className="min-w-0 truncate">{agent}</span>
                </PlaceRow>
              ) : null}
              {compacts ? (
                <PlaceRow
                  label="Compacts"
                  action={
                    onCompacts ? (
                      <RowAction
                        onClick={onCompacts}
                        label="Change when this chat compacts"
                      >
                        Change…
                      </RowAction>
                    ) : null
                  }
                >
                  <span className="min-w-0 truncate">{compacts}</span>
                </PlaceRow>
              ) : null}
            </dl>
            {onDetails ? (
              <Pressable
                onClick={onDetails}
                className="flex min-h-13 w-full items-center gap-3 rounded-md text-left text-base text-ink"
              >
                <span className="min-w-0 flex-1">Conversation details</span>
                <ChevronRight
                  aria-hidden
                  className="size-4 shrink-0 text-ink-ghost"
                />
              </Pressable>
            ) : null}
          </div>
        </ChatSheetBody>
      </ChatSheetContent>
    </Dialog>
  )
}

function PlaceRow({
  label,
  action,
  children,
}: {
  label: string
  action?: ReactNode
  children: ReactNode
}) {
  return (
    <div className="flex min-h-13 min-w-0 items-center gap-2">
      <dt className="w-18 shrink-0 text-sm text-ink-faint">{label}</dt>
      <dd className="flex min-w-0 flex-1 items-center">
        <span className="flex min-w-0 flex-1 items-center gap-2 text-base text-ink">
          {children}
        </span>
        {action}
      </dd>
    </div>
  )
}

/** A row's one action, its words flush with the sheet's edge. */
function RowAction({
  onClick,
  label,
  children,
}: {
  onClick: () => void
  /** What it does, said whole for a screen reader. */
  label: string
  children: ReactNode
}) {
  return (
    <Button
      variant="quiet"
      size="touch"
      aria-label={label}
      onClick={onClick}
      className="-mr-4"
    >
      {children}
    </Button>
  )
}

function CopyButton({ label, text }: { label: string; text: string }) {
  const [result, setResult] = useState<'copied' | 'failed' | null>(null)
  useEffect(() => {
    if (!result) return
    const timer = window.setTimeout(() => setResult(null), 1500)
    return () => window.clearTimeout(timer)
  }, [result])
  return (
    <>
      <IconButton
        label={label}
        size="touch"
        tooltip={false}
        onClick={() => {
          void copyTextToClipboard(text).then((ok) =>
            setResult(ok ? 'copied' : 'failed'),
          )
        }}
      >
        {result === 'copied' ? (
          <Check aria-hidden className="text-ok" />
        ) : (
          <Copy aria-hidden />
        )}
      </IconButton>
      <span role="status" className="sr-only">
        {result === 'copied'
          ? 'Copied'
          : result === 'failed'
            ? "Couldn't copy"
            : ''}
      </span>
    </>
  )
}
