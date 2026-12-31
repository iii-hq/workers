// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { ArrowUp, ListPlus, Loader2, Square } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { formatBinding, shortcutPlatform } from '@/lib/keybindings/bindings'
import { sendBinding, useSendKey } from '@/lib/send-key'
import { SendLockLatch, SendLockStrike } from '../send-lock/SendLockLatch'
import type { SendLock } from '../send-lock/use-send-lock'

interface SendButtonProps {
  streaming: boolean
  stopping: boolean
  hasContent: boolean
  /** With something written, a running turn takes it into its queue. */
  queues: boolean
  /** The person's own send waits until the chat can send. */
  waits: boolean
  disabled: boolean
  lock?: SendLock
  onSend: () => void
  onStop: () => void
}

/** One round button: Stop while a turn runs, Send once there is something to send. */
export function SendButton({
  streaming,
  stopping,
  hasContent,
  queues,
  waits,
  disabled,
  lock,
  onSend,
  onStop,
}: SendButtonProps) {
  const sendKey = useSendKey()
  if (streaming && !(queues && hasContent)) {
    return (
      <SendLockLatch lock={lock} sends={false}>
        <Action
          label={stopping ? 'stopping' : 'stop generating'}
          tooltip={stopping ? 'Stopping' : 'Stop generating'}
          variant="destructive"
          disabled={stopping}
          onClick={onStop}
        >
          {stopping ? (
            <Loader2 aria-hidden className="animate-spin" />
          ) : (
            <Square aria-hidden className="fill-current" />
          )}
        </Action>
      </SendLockLatch>
    )
  }
  const platform = shortcutPlatform()
  const keys = formatBinding(sendBinding(sendKey), platform).join(
    platform === 'mac' ? '' : '+',
  )
  return (
    <SendLockLatch lock={lock}>
      <Action
        label={
          lock?.on
            ? 'sending is locked'
            : waits
              ? 'waiting to send'
              : streaming
                ? 'queue message'
                : 'send message'
        }
        tooltip={
          waits
            ? 'Goes out as soon as the chat can send'
            : `${streaming ? 'Queue message' : 'Send message'} · ${keys}`
        }
        busy={waits}
        variant={hasContent ? 'default' : 'secondary'}
        disabled={disabled || lock?.on === true}
        onClick={onSend}
      >
        {waits ? (
          <Loader2 aria-hidden className="animate-spin" />
        ) : streaming ? (
          <ListPlus aria-hidden />
        ) : (
          <ArrowUp aria-hidden />
        )}
        <SendLockStrike />
      </Action>
    </SendLockLatch>
  )
}

function Action({
  label,
  tooltip,
  variant,
  disabled,
  busy,
  onClick,
  children,
}: {
  label: string
  tooltip: string
  variant: 'default' | 'secondary' | 'destructive'
  disabled: boolean
  busy?: boolean
  onClick: () => void
  children: ReactNode
}) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            variant={variant}
            size="icon-round"
            aria-label={label}
            disabled={disabled}
            aria-busy={busy || undefined}
            onClick={onClick}
          >
            {children}
          </Button>
        }
      />
      <TooltipContent side="top">{tooltip}</TooltipContent>
    </Tooltip>
  )
}
