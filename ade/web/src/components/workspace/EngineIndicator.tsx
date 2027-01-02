import { Check, Copy } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { useHomeAddress } from '@/components/engine/EngineHost'
import {
  EngineGlyph,
  EngineList,
  useEngineChoices,
} from '@/components/engine/EngineList'
import { engineUi } from '@/components/engine/engine-ui'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverDescription,
  PopoverHeader,
  PopoverTitle,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { getDefaultBackend } from '@/lib/backend'
import { copyTextToClipboard } from '@/lib/clipboard'
import { bootEngineId } from '@/lib/engine-storage'
import { switchEngine } from '@/lib/engine-switch'
import { engineKind } from '@/lib/engines'
import {
  type EngineConnectionInfo,
  getIiiClient,
  type IIIConnectionState,
} from '@/lib/iii-client'
import { cn } from '@/lib/utils'
import {
  EngineText,
  engineDisplay,
  isRemoteAddress,
  saysAddress,
} from './EngineAddress'

/**
 * The engine as the header names it: `host:port` of the engine the ADE
 * worker forwards to, or of the page's own WebSocket when the worker did
 * not say. The scheme and path add nothing a reader uses to tell two
 * engines apart; a default port is the host alone.
 */
export function engineHostLabel(url: string): string {
  try {
    const parsed = new URL(url)
    return parsed.port ? `${parsed.hostname}:${parsed.port}` : parsed.hostname
  } catch {
    return url
  }
}

/** The engine the indicator names: the reported one first, then the proxy. */
export function engineAddress(info: EngineConnectionInfo): string {
  return info.engineUrl ?? info.wsUrl
}

export function connectionStatusLabel(
  state: IIIConnectionState | 'failed' | 'unknown',
): string {
  switch (state) {
    case 'connected':
      return 'Connected'
    case 'connecting':
      return 'Connecting…'
    case 'reconnecting':
      return 'Reconnecting…'
    case 'failed':
      return 'Unable to connect'
    default:
      return 'Checking…'
  }
}

function statusTone(state: IIIConnectionState | 'failed' | 'unknown'): string {
  if (state === 'connected') return 'bg-ok'
  if (state === 'failed') return 'bg-destructive'
  return 'bg-warn'
}

interface EngineIndicatorProps {
  /** Real backend only: the demo has no engine to name. */
  enabled?: boolean
  /** `pill` is the menu bar's control with its popover: a 28px quiet
 Button, no fill at rest, a wash on hover and while the popover is open.
 `row` is a one-line readout for the phone's workspace sheet. */
  variant?: 'pill' | 'row'
  className?: string
}

/**
 * One fact in the engine popover, as a row: its name, the value in mono
 * (every value is something a person pastes elsewhere), and a copy button.
 * A missing value shows its placeholder and has nothing to copy.
 */
function EngineFact({
  label,
  copyName,
  value,
  address = false,
  placeholder,
}: {
  label: string
  /** What the copy button copies, for its accessible name. */
  copyName: string
  value: string | null
  /** It is an engine's address: covered when on another machine. */
  address?: boolean
  placeholder: string
}) {
  const hidden = address && value !== null && isRemoteAddress(value)
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = window.setTimeout(() => setCopied(false), 1500)
    return () => window.clearTimeout(timer)
  }, [copied])
  return (
    <div className="flex min-h-9 items-center gap-3 rounded-md px-2 hover:bg-surface-hover">
      <dt className="w-24 shrink-0 text-xs text-muted-foreground">{label}</dt>
      <dd className="flex min-w-0 flex-1 items-center gap-1">
        <span
          title={value && !hidden ? value : undefined}
          className={cn(
            'min-w-0 flex-1 truncate text-xs',
            value ? 'text-foreground tabular-nums' : 'text-muted-foreground',
          )}
        >
          {hidden ? (
            <EngineText nested={false} text={value} address={value} />
          ) : (
            (value ?? placeholder)
          )}
        </span>
        {value ? (
          <IconButton
            label={copied ? `Copied the ${copyName}` : `Copy the ${copyName}`}
            tooltip={copied ? 'Copied' : 'Copy'}
            size="xs"
            className="shrink-0"
            onClick={() => {
              void copyTextToClipboard(value).then((ok) => {
                if (ok) setCopied(true)
              })
            }}
          >
            {copied ? (
              <Check className="size-4" aria-hidden />
            ) : (
              <Copy className="size-4" aria-hidden />
            )}
          </IconButton>
        ) : null}
      </dd>
    </div>
  )
}

/**
 * Which iii engine this ADE is connected to, in view at all times: a
 * status dot and the engine's `host:port` in the header. The popover
 * spells it out — the engine URL, the namespace, the WebSocket this page
 * opened, the connection state — each with a copy button, so a person
 * running several engines can tell at a glance which one a chat goes to.
 */
export function EngineIndicator({
  enabled = getDefaultBackend().id === 'real',
  variant = 'pill',
  className,
}: EngineIndicatorProps) {
  const [info, setInfo] = useState<EngineConnectionInfo | null>(null)
  const [state, setState] = useState<IIIConnectionState | 'failed' | 'unknown'>(
    'unknown',
  )
  const [open, setOpen] = useState(false)
  const homeAddress = useHomeAddress(enabled)
  const choices = useEngineChoices(homeAddress)
  const currentId = bootEngineId()
  const current = choices.find((c) => c.id === currentId)

  useEffect(() => {
    if (!enabled) return
    let cancelled = false
    let off: (() => void) | undefined
    let retry: number | undefined
    // A failed bootstrap is not cached (`getIiiClient` starts afresh, or
    // joins whichever attempt the rest of the app has in flight), so the
    // indicator keeps asking, backing off, until a client comes up.
    const connect = (attempt: number) => {
      void getIiiClient()
        .then((client) => {
          if (cancelled) return
          setInfo(client.connection)
          off = client.addConnectionStateListener(setState)
        })
        .catch(() => {
          if (cancelled) return
          setState('failed')
          retry = window.setTimeout(
            () => connect(attempt + 1),
            Math.min(1000 * 2 ** attempt, 30_000),
          )
        })
    }
    connect(0)
    return () => {
      cancelled = true
      window.clearTimeout(retry)
      off?.()
    }
  }, [enabled])

  if (!enabled) return null

  const address = info
    ? engineAddress(info)
    : (current?.saved?.url ?? homeAddress ?? null)
  const label = address ? engineHostLabel(address) : 'engine'
  const kind = address ? engineKind(address) : (current?.kind ?? 'local')
  const status = connectionStatusLabel(state)
  const namespace = info?.namespace ?? 'default'
  const dot = (
    <span
      aria-hidden
      className={cn('size-2 shrink-0 rounded-full', statusTone(state))}
    />
  )

  const remote = address !== null && isRemoteAddress(address)

  // What a screen reader hears: the name its owner gave it, never an address.
  const spoken = !remote
    ? label
    : current?.saved && !saysAddress(current.name, address)
      ? current.name
      : 'on another machine'

  if (variant === 'row') {
    // A footnote, not a control: the dot, the state, then where.
    return (
      <Pressable
        className={cn(
          'flex min-h-9 min-w-0 items-center gap-2 rounded-md font-inter text-sm text-ink-faint',
          className,
        )}
        aria-label={`Engine: ${current?.saved && !remote ? `${current.name}, ` : ''}${spoken}, ${status}. Switch engine`}
        onClick={engineUi.openList}
      >
        {dot}
        <span className="shrink-0 text-ink">{status}</span>
        <span className="min-w-0 truncate tabular-nums">
          <EngineText
            text={current?.saved ? `${current.name} · ${label}` : label}
            address={address}
          />
        </span>
        <span className="ml-auto shrink-0 text-ink">Switch</span>
      </Pressable>
    )
  }

  const display = current?.saved
    ? { ...engineDisplay(current.saved.url), name: current.name }
    : address
      ? engineDisplay(address)
      : null
  const summary =
    state === 'connected'
      ? 'This page’s chats and workers run here.'
      : state === 'failed'
        ? 'Unable to reach this engine. Check that it’s running.'
        : null

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        aria-label={`Engine: ${spoken}, ${status}`}
        render={
          <Button
            variant="quiet"
            size="sm"
            className={cn('max-w-56', className)}
          />
        }
      >
        {dot}
        <EngineGlyph kind={kind} className="ml-0.5 text-ink-faint" />
        <span className="min-w-0 truncate font-inter text-xs font-normal tabular-nums">
          {display ? (
            <EngineText text={display.name} address={address} />
          ) : (
            'Engine'
          )}
          {display?.port ? (
            <span className="text-muted-foreground"> · {display.port}</span>
          ) : null}
          {state !== 'connected' && state !== 'unknown' ? (
            <span className="text-muted-foreground"> · {status}</span>
          ) : null}
        </span>
      </PopoverTrigger>
      <PopoverContent align="end" sideOffset={8} className="w-88">
        <PopoverHeader>
          <div className="flex items-center gap-2">
            {dot}
            <EngineGlyph kind={kind} className="text-ink-faint" />
            <PopoverTitle>
              {display ? (
                <EngineText
                  nested={false}
                  text={display.name}
                  address={address}
                />
              ) : (
                'Engine'
              )}
              <span className="font-normal text-muted-foreground">
                {' '}
                · {status}
              </span>
            </PopoverTitle>
          </div>
          {summary ? <PopoverDescription>{summary}</PopoverDescription> : null}
        </PopoverHeader>
        <dl className="-mx-1 flex flex-col border-t border-border pt-1.5 font-inter">
          <EngineFact
            label="Engine URL"
            copyName="engine URL"
            address
            value={info?.engineUrl ?? null}
            placeholder={info ? 'Not reported by this ADE worker' : '…'}
          />
          <EngineFact
            label="Namespace"
            copyName="namespace"
            value={info ? namespace : null}
            placeholder="…"
          />
          <EngineFact
            label="Page socket"
            copyName="page's WebSocket URL"
            address
            value={info?.wsUrl ?? null}
            placeholder="…"
          />
        </dl>
        <div className="-mx-1 flex flex-col gap-1 border-t border-border pt-2">
          <p className="px-2 text-xs text-ink-faint">Switch engine</p>
          <EngineList
            choices={choices}
            currentId={currentId}
            onSwitch={(choice) => {
              setOpen(false)
              void switchEngine(choice)
            }}
            onRemove={(choice) => {
              setOpen(false)
              engineUi.askRemove(choice)
            }}
            onTrust={(choice) => {
              setOpen(false)
              engineUi.askTrust(choice)
            }}
            onAdd={() => {
              setOpen(false)
              engineUi.openAdd()
            }}
          />
        </div>
      </PopoverContent>
    </Popover>
  )
}
