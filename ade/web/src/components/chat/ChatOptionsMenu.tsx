import { Ellipsis } from '@iii-workers/icons'
import {
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
  useEffect,
  useRef,
} from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { SheetDensityContext } from '@/components/ui/SheetNavigation'
import { cn } from '@/lib/utils'

const CHOICE = '[data-sheet-choice]:not(:disabled)'

/** The choices in sight, without what is only kept mounted. */
const choicesIn = (place: HTMLElement) =>
  [...place.querySelectorAll<HTMLElement>(CHOICE)].filter(
    (choice) => !choice.closest('[hidden], .hidden'),
  )

/**
 * The arrows walk the rows, as in a menu. A page's options are radio buttons,
 * which would take each one passed: here Enter or Space takes it.
 */
function onKeyDown(event: KeyboardEvent<HTMLElement>) {
  const from = event.target as HTMLElement
  if (!from.matches(CHOICE)) return
  if (event.key === 'Enter' && from instanceof HTMLInputElement) {
    event.preventDefault()
    from.click()
  }
  if (!event.key.startsWith('Arrow')) return
  event.preventDefault()
  const choices = choicesIn(event.currentTarget)
  const step = event.key === 'ArrowUp' || event.key === 'ArrowLeft' ? -1 : 1
  choices.at((choices.indexOf(from) + step) % choices.length)?.focus()
}

/** The desktop composer's "Chat options": its button, and what it opens. */
export function ChatOptionsMenu({
  open,
  hidden,
  onOpenChange,
  atList,
  keepMounted,
  className,
  children,
}: {
  open: boolean
  /** Without its button, only what it keeps mounted. */
  hidden: boolean
  onOpenChange: (open: boolean) => void
  /** The list of choices is shown, not one choice's page. */
  atList: boolean
  keepMounted?: boolean
  className?: string
  children: ReactNode
}) {
  // Back from a page, the focus is where it left the list, or on the first
  // choice: the menu was opened on that page, or the row is off or gone.
  const left = useRef<HTMLElement | null>(null)
  const onPage = useRef(false)
  const content = useRef<HTMLDivElement>(null)
  const onClickCapture = (event: MouseEvent<HTMLElement>) => {
    if (atList) left.current = (event.target as Element).closest(CHOICE)
  }
  useEffect(() => {
    const back = onPage.current && atList && open
    onPage.current = open && !atList
    if (!atList) return
    if (back && content.current) {
      const choices = choicesIn(content.current)
      const row = choices.find((choice) => choice === left.current)
      ;(row ?? choices[0])?.focus()
    }
    left.current = null
  }, [atList, open])

  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      {/* Not over the open page, when the focus comes from the keyboard. */}
      <Tooltip disabled={open}>
        <TooltipTrigger
          render={
            <PopoverTrigger
              render={
                <Button
                  variant="quiet"
                  size="icon"
                  className={hidden ? 'hidden' : 'shrink-0'}
                  aria-label="Chat options"
                />
              }
            />
          }
        >
          <Ellipsis aria-hidden className="size-4" />
        </TooltipTrigger>
        <TooltipContent side="top">Chat options</TooltipContent>
      </Tooltip>
      <PopoverContent
        keepMounted={keepMounted}
        side="top"
        align="start"
        sideOffset={8}
        collisionPadding={12}
        aria-label="Chat options"
        onKeyDown={onKeyDown}
        onClickCapture={onClickCapture}
        className={cn(
          'max-h-[min(32rem,var(--available-height))] w-[min(20rem,calc(100vw-24px))] overflow-hidden',
          className,
        )}
      >
        <SheetDensityContext.Provider value="menu">
          {/* The rows reach the edge, like a menu's. */}
          <div ref={content} className="-m-2.5 flex min-h-0 flex-1 flex-col">
            {children}
          </div>
        </SheetDensityContext.Provider>
      </PopoverContent>
    </Popover>
  )
}
