import type { ReactElement, ReactNode } from 'react'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import { type ProjectColor, tildePath } from '@/lib/backend/projects'

const plural = new Intl.PluralRules('en')

/**
 * Where a project or a project-less chat lives, on hover: a small card
 * beside the sidebar with the name, the chat count, and each folder on its
 * own line in Geist Mono. A long path drops its middle the way Finder does
 * (`~/Downloads/sk…ng/references`), so it stays one line and keeps both
 * where it lives and the folder's own name. The list itself stays one quiet
 * line per row.
 */
export function FolderHoverCard({
  trigger,
  name,
  folders,
  color,
  count,
  status,
  disabled,
}: {
  /** The element that shows the card while hovered (rendered as is). */
  trigger: ReactElement
  /** A project's name; absent for a chat, whose title is already on screen. */
  name?: string
  folders: readonly string[]
  color?: ProjectColor
  /** The project's chat count. */
  count?: number
  /** What a folded project says of its chats. */
  status?: ReactNode
  disabled?: boolean
}) {
  if (folders.length === 0) return trigger
  return (
    <Tooltip disabled={disabled}>
      <TooltipTrigger render={trigger} />
      <TooltipContent side="right" align="start" sideOffset={10}>
        <span
          data-folder-card=""
          className="flex w-max max-w-72 min-w-0 flex-col gap-2 py-1 font-inter"
        >
          {name ? (
            <span className="flex min-w-0 flex-col">
              <span className="truncate text-sm font-medium text-ink">
                {name}
              </span>
              {count !== undefined ? (
                <span className="text-xs text-ink-faint tabular-nums">
                  {plural.select(count) === 'one'
                    ? `${count} chat`
                    : `${count} chats`}
                </span>
              ) : null}
              {status ? (
                <span data-folder-card-status="" className="mt-1 flex text-xs">
                  {status}
                </span>
              ) : null}
            </span>
          ) : null}
          <span className="flex min-w-0 flex-col gap-1.5">
            {folders.map((folder) => (
              <span key={folder} className="flex min-w-0 items-center gap-2">
                <FolderGlyph color={color} />
                <span className="flex min-w-0 flex-1 font-mono text-xs leading-4 text-ink-faint">
                  <MiddleTruncatePath
                    path={tildePath(folder)}
                    title={folder}
                    keepMono
                  />
                </span>
              </span>
            ))}
          </span>
        </span>
      </TooltipContent>
    </Tooltip>
  )
}
