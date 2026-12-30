import uiClasses from '@iii-dev/console-ui/ui-classes'
import { type CSSProperties, useState } from 'react'
import { Switch } from '@/components/shadcn/switch'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { ObserverIcon } from '@/components/ui/ObserverIcon'
import { Pressable } from '@/components/ui/Pressable'
import type { ChatWatch } from '@/hooks/use-watches'
import { cn } from '@/lib/utils'
import { watchLine } from '@/lib/watches'

/**
 * One watch in the Observers section: what is being watched and how it stands
 * (and until when, if the worker says so), with its switch; after it ended,
 * why. The row opens the details of its observer.
 */
export function WatchRow({
  watch,
  open,
  onOpen,
  onTurnOff,
}: {
  watch: ChatWatch
  /** Its details are open. */
  open: boolean
  onOpen: () => void
  onTurnOff: (watch: ChatWatch) => Promise<void>
}) {
  const [confirming, setConfirming] = useState(false)
  const { live } = watch.state
  const { label, detail } = watchLine(watch.state)
  return (
    <div
      className={uiClasses.treeItem}
      style={{ '--iii-ui-tree-row': '2.75rem' } as CSSProperties}
      data-watch-row={live ? 'live' : 'ended'}
    >
      <Pressable
        aria-label={`Show ${label}${detail ? `, ${detail}` : ''}`}
        aria-current={open ? 'true' : undefined}
        title={detail ? `${label} · ${detail}` : label}
        className="flex min-w-0 flex-1 items-center self-stretch rounded-sm text-left"
        onClick={onOpen}
      >
        <span className={uiClasses.treeItemIcon}>
          <span className={cn('flex', live && 'text-warn')}>
            <ObserverIcon size={16} aria-hidden />
          </span>
        </span>
        <span className="flex min-w-0 flex-1 flex-col">
          <span className={cn(uiClasses.treeItemLabel, 'text-ink')}>
            {label}
          </span>
          {detail ? (
            <span className="truncate text-xs text-ink-faint">{detail}</span>
          ) : null}
        </span>
      </Pressable>
      {live ? (
        <span className={uiClasses.treeItemTrailing}>
          <Switch
            checked
            aria-label={label}
            onCheckedChange={() => setConfirming(true)}
          />
        </span>
      ) : null}
      <ConfirmDialog
        open={confirming}
        onOpenChange={setConfirming}
        title={`Stop watching ${watch.state.thing ?? 'this'}?`}
        description="This chat is no longer told about it. If the agent is waiting for it, it gets a message that its observer was removed. To watch it again, ask in the chat."
        confirmLabel="Stop watching"
        busyLabel="Stopping…"
        tone="danger"
        onConfirm={() => onTurnOff(watch)}
      />
    </div>
  )
}
