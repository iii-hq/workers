import { Tooltip } from '@base-ui/react/tooltip'
import { type RefObject, useLayoutEffect, useState } from 'react'
import { cn } from '@/lib/utils'

/** What a row says, for the card beside it. */
export interface RowText {
  name: string
  detail?: string
  /** Where it comes from. */
  origin?: string
}

/** The narrowest card worth reading, with the gaps at its sides. */
const CARD_ROOM = 264

/** Where the card goes, when the row had to cut off any of its text. */
function useCardSide(
  row: HTMLElement | null,
  text: RowText | undefined,
  frameRef: RefObject<HTMLElement | null>,
) {
  const [side, setSide] = useState<'right' | 'top' | 'bottom' | null>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: new words in the same row are measured again.
  useLayoutEffect(() => {
    if (!row) return setSide(null)
    const measure = () => {
      const cutOff = [...row.querySelectorAll<HTMLElement>('.truncate')].some(
        (part) => part.scrollWidth > part.clientWidth,
      )
      if (!cutOff) return setSide(null)
      const { left, right, top } = row.getBoundingClientRect()
      const room = Math.max(left, window.innerWidth - right)
      // A menu without room above the composer hangs below it; the card is on
      // the far side of the menu then too, and never over the draft.
      const below =
        top >=
        (frameRef.current?.getBoundingClientRect().bottom ??
          Number.POSITIVE_INFINITY)
      setSide(room >= CARD_ROOM ? 'right' : below ? 'bottom' : 'top')
    }
    measure()
    const sizes = new ResizeObserver(measure)
    sizes.observe(row)
    // The room beside the menu can change while the row stays as wide.
    window.addEventListener('resize', measure)
    return () => {
      sizes.disconnect()
      window.removeEventListener('resize', measure)
    }
  }, [row, text?.name, text?.detail, text?.origin, frameRef])
  return side
}

/**
 * The highlighted row in full, on a card beside the menu, when the row had to
 * cut it off. Where the page has no room at either side it goes above the
 * menu, as wide as that, or it would cover the rows the arrow keys lead to.
 * It is for the eyes: a screen reader has the whole text in the row itself.
 * Without a pointer or arrow keys no row is looked at, only picked, so a
 * touch screen has no card over the other rows.
 */
export function RowInFull({
  rowId,
  text,
  frameRef,
}: {
  rowId: string | null
  text: RowText | undefined
  /** The composer the menu hangs at. */
  frameRef: RefObject<HTMLElement | null>
}) {
  const [row, setRow] = useState<HTMLElement | null>(null)
  // After every render: another row can stand under the same number.
  useLayoutEffect(() => {
    setRow(rowId === null ? null : document.getElementById(rowId))
  })
  const side = useCardSide(row, text, frameRef)
  const beside = side === 'right'
  return (
    <Tooltip.Root open={side !== null && text !== undefined}>
      <Tooltip.Portal>
        <Tooltip.Positioner
          anchor={beside ? row : row?.closest('[data-composer-menu]')}
          side={side ?? 'right'}
          align="start"
          sideOffset={beside ? 12 : 8}
          collisionPadding={12}
          collisionAvoidance={{
            side: beside ? 'flip' : 'none',
            align: 'shift',
            fallbackAxisSide: 'none',
          }}
          className="pointer-events-none z-50 data-anchor-hidden:invisible [@media(hover:none)]:hidden"
        >
          <Tooltip.Popup
            aria-hidden
            data-composer-menu-row=""
            className={cn(
              'max-h-(--available-height) w-max overflow-hidden rounded-xl bg-popover px-3 py-2.5 font-inter text-sm text-popover-foreground shadow-floating ring-1 ring-popover-edge',
              beside
                ? 'max-w-[min(20rem,var(--available-width))]'
                : 'max-w-(--anchor-width)',
            )}
          >
            <p className="font-medium break-words">{text?.name}</p>
            {text?.detail ? (
              <p className="mt-0.5 break-words whitespace-pre-line text-muted-foreground">
                {text.detail}
              </p>
            ) : null}
            {text?.origin ? (
              <p className="mt-1.5 text-xs break-words text-muted-foreground">
                {text.origin}
              </p>
            ) : null}
          </Tooltip.Popup>
        </Tooltip.Positioner>
      </Tooltip.Portal>
    </Tooltip.Root>
  )
}
