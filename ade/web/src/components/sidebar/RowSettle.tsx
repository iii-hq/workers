/**
 * Settling from the list, by the button and the menu entry of a chat's row.
 *
 * From T3 Code (the settle button of apps/web/src/components/sidebar/
 * SidebarThreadRow.tsx, at 9f4b213675). Copyright (c) 2026 T3 Tools Inc., MIT:
 * see ade/NOTICE. Changed for iii: the console's parts and icons.
 */
import { Check, RotateCcw } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ChatMenuItem } from '@/components/ui/ChatMenu'
import { TreeItemAction } from '@/components/ui/TreeItemAction'
import type { SettleView } from '@/lib/chat-settled'
import { SWEEP_HANDLE } from './use-archive-sweep'

export interface RowSettleActions extends SettleView {
  /** `keyboard`: what was used is gone with the row, focus goes to Undo. */
  onToggle: (keyboard: boolean) => void
}

const WORDS = {
  open: 'Settle',
  held: 'Settle',
  soon: 'Keep open',
  settled: 'Reopen',
}

/** Among a row's controls, for a pointer that hovers. */
export function RowSettleButton({
  title,
  state,
  note,
  onToggle,
}: RowSettleActions & { title: string }) {
  if (state === 'held') return null
  const label = WORDS[state]
  const Icon = state === 'open' ? Check : RotateCcw
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <TreeItemAction
            data-pointer="fine"
            {...(state === 'open' ? { [SWEEP_HANDLE]: 'settle' } : {})}
            aria-label={`${label.toLowerCase()} ${title}`}
            onClick={(event) => onToggle(event.detail === 0)}
          >
            <Icon aria-hidden />
          </TreeItemAction>
        }
      />
      <TooltipContent side="bottom" sideOffset={8}>
        {note ? `${note}. ${label}?` : label}
      </TooltipContent>
    </Tooltip>
  )
}

export function SettleMenuEntry({ state, note, onToggle }: RowSettleActions) {
  const Icon = state === 'open' || state === 'held' ? Check : RotateCcw
  return (
    <ChatMenuItem
      disabled={state === 'held'}
      onClick={(event) => onToggle(event.detail === 0)}
    >
      <Icon aria-hidden />
      {note ? (
        <span className="flex flex-col">
          {WORDS[state]}
          <span className="text-xs">{note}</span>
        </span>
      ) : (
        WORDS[state]
      )}
    </ChatMenuItem>
  )
}

/** The line above the composer of a settled chat. */
export function SettledLine({
  state,
  note = 'Settled',
  onReopen,
}: SettleView & {
  /** `keyboard`: the button had the focus, and is gone with the line. */
  onReopen: (keyboard: boolean) => void
}) {
  return (
    <div
      data-settled-line=""
      className="mb-1 flex min-w-0 items-center gap-1.5 px-1 font-inter text-xs text-ink-faint"
    >
      <Check aria-hidden className="size-4 shrink-0" />
      <span className="min-w-0 truncate">{note}</span>
      <span aria-hidden>·</span>
      <Button
        variant="link"
        size="xs"
        className="-ml-2"
        onClick={(event) => onReopen(event.detail === 0)}
      >
        {WORDS[state]}
      </Button>
    </div>
  )
}
