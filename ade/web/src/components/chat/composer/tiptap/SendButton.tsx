// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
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

interface SendButtonProps {
  streaming: boolean
  stopping: boolean
  hasContent: boolean
  /** With something written, a running turn takes it into its queue. */
  queues: boolean
  disabled: boolean
  onSend: () => void
  onStop: () => void
}

/** One round button: Stop while a turn runs, Send once there is something to send. */
export function SendButton({
  streaming,
  stopping,
  hasContent,
  queues,
  disabled,
  onSend,
  onStop,
}: SendButtonProps) {
  const sendKey = useSendKey()
  if (streaming && !(queues && hasContent)) {
    return (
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
    )
  }
  const platform = shortcutPlatform()
  const keys = formatBinding(sendBinding(sendKey), platform).join(
    platform === 'mac' ? '' : '+',
  )
  return (
    <Action
      label={streaming ? 'queue message' : 'send message'}
      tooltip={`${streaming ? 'Queue message' : 'Send message'} · ${keys}`}
      variant={hasContent ? 'default' : 'secondary'}
      disabled={disabled}
      onClick={onSend}
    >
      {streaming ? <ListPlus aria-hidden /> : <ArrowUp aria-hidden />}
    </Action>
  )
}

function Action({
  label,
  tooltip,
  variant,
  disabled,
  onClick,
  children,
}: {
  label: string
  tooltip: string
  variant: 'default' | 'secondary' | 'destructive'
  disabled: boolean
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
