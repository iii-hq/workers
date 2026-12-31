import { type ReactElement, type ReactNode, useRef } from 'react'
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
 * What a heading of the list is, on hover: a small card beside the sidebar with
 * the name, the chat count, what a folded one says of its chats, and each
 * folder on its own line in Geist Mono. A long path drops its middle the way
 * Finder does (`~/Downloads/sk…ng/references`), so it stays one line and keeps
 * both where it lives and the folder's own name. The list itself stays one
 * quiet line per row.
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
  name: string
  /** None for a person's own group. */
  folders: readonly string[]
  color?: ProjectColor
  count: number
  /** What a folded one says of its chats, in words: under the pointer its
   *  symbol gives way to the buttons. */
  status?: ReactNode
  disabled?: boolean
}) {
  const at = useRef<HTMLButtonElement>(null)
  /* Beside the whole line, not over the buttons that end it. */
  const beside = () => {
    const own = at.current?.getBoundingClientRect()
    const line = at.current?.parentElement?.getBoundingClientRect()
    return 10 + (own && line ? line.right - own.right : 0)
  }
  return (
    <Tooltip disabled={disabled}>
      <TooltipTrigger ref={at} render={trigger} />
      <TooltipContent side="right" align="start" sideOffset={beside}>
        <span
          data-folder-card=""
          className="flex w-max max-w-72 min-w-0 flex-col gap-2 py-1 font-inter"
        >
          <span className="flex min-w-0 flex-col">
            <span className="truncate text-sm font-medium text-ink">
              {name}
            </span>
            <span className="text-xs text-ink-faint tabular-nums">
              {plural.select(count) === 'one'
                ? `${count} chat`
                : `${count} chats`}
            </span>
            {status ? (
              <span data-folder-card-status="" className="mt-1 flex text-xs">
                {status}
              </span>
            ) : null}
          </span>
          {folders.length > 0 ? (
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
          ) : null}
        </span>
      </TooltipContent>
    </Tooltip>
  )
}
