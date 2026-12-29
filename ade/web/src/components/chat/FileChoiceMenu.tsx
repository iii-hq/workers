import type { RefObject } from 'react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
} from '@/components/ui/DropdownMenu'
import type { SeveralFilesError } from '@/lib/find-chat-file'

/** The files a link can mean, at the link: one press opens one. */
export function FileChoiceMenu({
  choice,
  open,
  onOpenChange,
  link,
  onChoose,
}: {
  choice: SeveralFilesError
  open: boolean
  onOpenChange: (open: boolean) => void
  link: RefObject<HTMLButtonElement | null>
  onChoose: (path: string) => void
}) {
  return (
    <DropdownMenu open={open} onOpenChange={onOpenChange}>
      <DropdownMenuContent
        anchor={link}
        finalFocus={link}
        aria-label="Files this link can mean"
        className="max-w-[min(32rem,calc(100vw-20px))]"
      >
        {choice.files.map((path) => {
          const at = path.lastIndexOf('/')
          return (
            <DropdownMenuItem
              key={path}
              title={path}
              onSelect={() => onChoose(path)}
            >
              <span className="shrink-0">{path.slice(at + 1)}</span>
              {/* Cut at its beginning: folders differ at their end. */}
              <span
                dir="rtl"
                className="min-w-0 truncate text-left text-xs text-ink-faint"
              >
                <bdi dir="ltr">{folderOf(path.slice(0, at), choice.root)}</bdi>
              </span>
            </DropdownMenuItem>
          )
        })}
        {choice.more ? (
          <p className="px-2 py-1 text-xs text-ink-faint">More files fit</p>
        ) : null}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** As seen from the chat's folder, or in full when it is outside. */
function folderOf(folder: string, root: string): string {
  return folder.startsWith(`${root}/`) ? folder.slice(root.length + 1) : folder
}
