/**
 * After T3 Code (apps/mobile/src/features/settings/
 * SettingsThreadRowsRouteScreen.tsx at 12de944f25). Copyright (c) 2026 T3 Tools
 * Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's settings rows, and no row to reset them.
 */
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { SettingsRow } from '@/components/ui/Settings'
import { useMediaQuery } from '@/hooks/use-media-query'
import {
  changeRowSwipe,
  ROW_SWIPES,
  type RowSwipe,
  type RowSwipes,
  useRowSwipes,
} from '@/lib/row-swipes'

const OPTIONS: Record<RowSwipe, string> = {
  archive: 'Archive',
  snooze: 'Snooze',
  pin: 'Pin',
}

/** Settings › Appearance, on a touchscreen: what a swipe on a chat does. */
export function RowSwipeSettings({
  id,
}: {
  /** The row's anchor, for settings search. */
  id?: string
}) {
  const swipes = useRowSwipes()
  // Wherever a finger can be; a list that fills a narrow page swipes too.
  if (!useMediaQuery('(hover: none), (any-pointer: coarse)')) return null
  const choice = (slot: keyof RowSwipes, label: string) => (
    <Select
      value={swipes[slot]}
      onValueChange={(value) => changeRowSwipe(slot, value as RowSwipe)}
      items={OPTIONS}
    >
      <SelectTrigger
        aria-label={label}
        className="h-9 min-w-40 border-border bg-card text-sm hover:bg-surface-hover"
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent align="end">
        {ROW_SWIPES.map((swipe) => (
          <SelectItem key={swipe} value={swipe}>
            {OPTIONS[swipe]}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
  return (
    <>
      <SettingsRow
        id={id}
        label="Swipe a chat"
        description="A long swipe to the left does this at once. A short one shows it as a button."
        control={choice('full', 'Swipe a chat')}
      />
      <SettingsRow
        label="Second swipe button"
        description="Stands beside it after a short swipe. Snooze asks how long."
        control={choice('second', 'Second swipe button')}
      />
    </>
  )
}
