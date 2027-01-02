/**
 * From T3 Code (`SnoozeMenuButton` and `SnoozeWakeLabel` of apps/web/src/
 * components/sidebar/SidebarThreadRow.tsx, `pickSnoozePreset` of
 * components/Sidebar.snooze.ts and `SnoozedThreadStatusLine` of
 * components/chat/ThreadStatusLine.tsx, at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's menu parts, icons and tokens; one set of
 * lines for the row's clock, a row's menu and a group's.
 */
import { Clock } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { DropdownMenuSeparator } from '@/components/shadcn/dropdown-menu'
import { ChatMenuItem } from '@/components/ui/ChatMenu'
import type { SnoozeWish } from '@/hooks/use-chat-placement'
import { useClockValue } from '@/hooks/use-clock-value'
import type { ChatSnooze } from '@/lib/chat-snooze'
import { requestCustomSnooze } from '@/lib/custom-snooze-request'
import { tellListFailure } from '@/lib/list-failure'
import {
  pickSnoozePreset,
  resolveSnoozePresets,
  type SnoozePreset,
  snoozeWakeLabel,
} from '@/lib/snooze-times'

/** The time a choice stands for now; says so when that has passed. */
export function snoozeAsPicked(
  shown: readonly SnoozePreset[],
  id: string,
): SnoozeWish {
  const picked = pickSnoozePreset(shown, id, new Date())
  if (!picked) {
    tellListFailure('That snooze time has passed. Choose another time.')
    return null
  }
  return picked.until === undefined ? {} : { until: picked.until }
}

/** The lines of a Snooze menu. They mount with it, and read the time then. */
export function SnoozeMenuItems({
  onSnooze,
}: {
  onSnooze: (to: { until?: number }, keyboard: boolean) => void
}) {
  const [shown] = useState(() => resolveSnoozePresets(new Date()))
  return (
    <>
      {shown.map((preset) => (
        <ChatMenuItem
          key={preset.id}
          className="pointer-coarse:min-h-11"
          onClick={(event) => {
            const picked = snoozeAsPicked(shown, preset.id)
            if (picked) onSnooze(picked, event.detail === 0)
          }}
        >
          {preset.label}
          {preset.whenLabel ? (
            <span className="ml-auto pl-4 text-xs text-muted-foreground tabular-nums">
              {preset.whenLabel}
            </span>
          ) : null}
        </ChatMenuItem>
      ))}
      <DropdownMenuSeparator className="my-1.5" />
      <ChatMenuItem
        className="pointer-coarse:min-h-11"
        onClick={() => {
          void requestCustomSnooze().then((custom) => {
            if (custom) onSnooze({ until: custom.until }, custom.keyboard)
          })
        }}
      >
        Custom…
      </ChatMenuItem>
    </>
  )
}

/** How long it still sleeps, in a row's time slot. */
export function SnoozeWakeLabel({ until }: { until: number | undefined }) {
  const left = useClockValue((now) => snoozeWakeLabel(until, now))
  return (
    <span
      data-snoozed=""
      className="inline-flex items-center gap-1 text-accent-ink tabular-nums"
    >
      {/* The clock tells a wake time from an age at a glance. */}
      <Clock aria-hidden className="size-4 shrink-0" />
      {left}
    </span>
  )
}

/** The line above the composer of a chat that sleeps. */
export function SnoozedLine({
  snooze,
  onWake,
}: {
  snooze: ChatSnooze
  /** `keyboard`: the button had the focus, and is gone with the line. */
  onWake: (keyboard: boolean) => void
}) {
  const { until } = snooze
  const left = useClockValue((now) => snoozeWakeLabel(until, now))
  return (
    <div
      data-snoozed-line=""
      className="mb-1 flex min-w-0 items-center gap-1.5 px-1 font-inter text-xs text-ink-faint"
    >
      <Clock aria-hidden className="size-4 shrink-0" />
      <span className="min-w-0 truncate">
        {until === undefined ? 'Snoozed' : `Snoozed, ${left} left`}
      </span>
      <span aria-hidden>·</span>
      <Button
        variant="link"
        size="xs"
        className="-ml-2"
        onClick={(event) => onWake(event.detail === 0)}
      >
        Wake now
      </Button>
    </div>
  )
}
