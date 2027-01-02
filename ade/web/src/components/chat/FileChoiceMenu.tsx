import { type RefObject, useId, useRef } from 'react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
} from '@/components/ui/DropdownMenu'
import type { SeveralFilesError } from '@/lib/find-chat-file'
import { requestPaletteOpen } from '@/lib/palette/open-request'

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
  const moreId = useId()
  const searches = useRef(false)
  return (
    <DropdownMenu
      open={open}
      onOpenChange={onOpenChange}
      onOpenChangeComplete={(isOpen) => {
        if (isOpen || !searches.current) return
        searches.current = false
        // Once the menu is gone: the search gives the keyboard back to what had
        // it before.
        link.current?.focus()
        requestPaletteOpen({ query: `#${choice.path}` })
      }}
    >
      <DropdownMenuContent
        anchor={link}
        finalFocus={link}
        aria-label="Files this link can mean"
        aria-describedby={choice.more === 'elsewhere' ? moreId : undefined}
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
              {/* Nothing is cut: two rows may differ in any part of the folder. */}
              <span className="flex min-w-0 flex-wrap items-baseline gap-x-2 [overflow-wrap:anywhere]">
                <span>{path.slice(at + 1)}</span>
                <span className="min-w-0 text-xs text-ink-faint">
                  {folderOf(path.slice(0, at), choice.root)}
                </span>
              </span>
            </DropdownMenuItem>
          )
        })}
        {choice.more === 'here' ? (
          <DropdownMenuItem
            onSelect={() => {
              searches.current = true
            }}
          >
            <span className="min-w-0 text-xs text-ink-faint [overflow-wrap:anywhere]">
              {`More files fit: search ${choice.root.slice(choice.root.lastIndexOf('/') + 1)}`}
            </span>
          </DropdownMenuItem>
        ) : null}
        {choice.more === 'elsewhere' ? (
          <p id={moreId} className="px-2 py-1 text-xs text-ink-faint">
            More files may fit
          </p>
        ) : null}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** As seen from the chat's folder, or in full when it is outside. */
function folderOf(folder: string, root: string): string {
  return folder.startsWith(`${root}/`) ? folder.slice(root.length + 1) : folder
}
