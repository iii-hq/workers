import { Search, Sidebar, SquarePen } from '@iii-workers/icons'
import { IconButton } from '@/components/ui/IconButton'
import { navRowVariants } from '@/components/ui/nav-row'
import { Pressable } from '@/components/ui/Pressable'
import { hoverTitle } from '@/lib/keybindings/registry'
import { requestPaletteOpen } from '@/lib/palette/open-request'
import { cn } from '@/lib/utils'

/**
 * Search and New chat above a list a worker draws. They are the console's, so
 * every chat stays in reach whatever that list shows.
 */
export function ListTop({
  narrow = false,
  toggleGutter = false,
  onCreate,
  onClose,
}: {
  narrow?: boolean
  toggleGutter?: boolean
  onCreate?: () => void
  onClose?: () => void
}) {
  const size = narrow ? 'touch' : 'sm'
  return (
    <nav
      aria-label="Chat actions"
      className={cn(
        'flex items-center gap-1 px-2 pb-1',
        toggleGutter ? 'pt-3 pr-10' : 'pt-2.5',
      )}
    >
      <Pressable
        onClick={() => requestPaletteOpen()}
        aria-label="Search and commands"
        title={hoverTitle('Search and commands', 'palette.toggle')}
        className={cn(
          navRowVariants(),
          'min-w-0 flex-1 gap-2.5 rounded-sm px-2.5 font-inter font-medium',
          narrow ? 'h-12 text-base' : 'h-8 text-sm',
        )}
      >
        <Search className="size-4 shrink-0" aria-hidden />
        <span className="min-w-0 flex-1 truncate">Search</span>
      </Pressable>
      {onCreate ? (
        <IconButton label="New chat" size={size} onClick={onCreate}>
          <SquarePen aria-hidden />
        </IconButton>
      ) : null}
      {onClose ? (
        <IconButton
          label="Hide chats"
          tooltip={false}
          size="touch"
          onClick={onClose}
        >
          <Sidebar className="size-5" aria-hidden />
        </IconButton>
      ) : null}
    </nav>
  )
}
