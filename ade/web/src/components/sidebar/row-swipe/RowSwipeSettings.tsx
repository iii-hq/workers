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
  // Rows swipe there (`touch` of ConversationSidebar).
  if (!useMediaQuery('(hover: none)')) return null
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
