import { Plus } from '@iii-workers/icons'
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

/** The desktop composer's "+": files and this chat's other choices. */
export function ChatOptionsMenu({
  open,
  onOpenChange,
  onClosed,
  atList,
  children,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** Its closing animation is over: it no longer holds the focus. */
  onClosed?: () => void
  /** The list of choices is shown, not one choice's page. */
  atList: boolean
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
    <Popover
      open={open}
      onOpenChange={onOpenChange}
      onOpenChangeComplete={(next) => {
        if (!next) onClosed?.()
      }}
    >
      {/* Not over the open page, when the focus comes from the keyboard. */}
      <Tooltip disabled={open}>
        <TooltipTrigger
          render={
            <PopoverTrigger
              render={
                <Button
                  variant="secondary"
                  size="icon"
                  className="shrink-0"
                  data-chat-options-trigger=""
                  aria-label="Files and chat options"
                />
              }
            />
          }
        >
          <Plus aria-hidden className="size-4" />
        </TooltipTrigger>
        <TooltipContent side="top">Files and chat options</TooltipContent>
      </Tooltip>
      <PopoverContent
        flush
        side="top"
        align="start"
        sideOffset={8}
        collisionPadding={12}
        aria-label="Files and chat options"
        onKeyDown={onKeyDown}
        onClickCapture={onClickCapture}
        className="max-h-[min(32rem,var(--available-height))] w-[min(20rem,calc(100vw-24px))]"
      >
        <SheetDensityContext.Provider value="menu">
          <div ref={content} className="contents">
            {children}
          </div>
        </SheetDensityContext.Provider>
      </PopoverContent>
    </Popover>
  )
}
