import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { ArrowLeftRight, Settings } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { getDefaultBackend } from '@/lib/backend'
import { useClaudeAccounts } from '@/lib/backend/claude-accounts'
import { resetShort } from '@/lib/claude-accounts-words'
import { requestModelLibrary } from '@/lib/model-library/open'
import type { ProviderListEntry } from '@/lib/models-catalog'
import type { ProviderAccount } from '@/lib/provider-accounts'
import {
  CONNECTION_DESCRIPTION,
  CONNECTION_LABEL,
  connectionKindOf,
} from '@/lib/provider-connection'
import { cn } from '@/lib/utils'
import { AccountDot, UsageMeter } from './AccountCard'
import { requestClaudeAccountsDialog } from './claude-accounts-dialog-request'
import { ConnectionIcon } from './ModelIdentity'
import { ModelMark } from './ModelMark'

export interface ModelDetailsProps {
  modelId: string | null
  modelLabel: string
  providerId: string | null
  providerLabel: string | null
  provider?: ProviderListEntry
  account: ProviderAccount | null
  /** The provider is missing from the catalog right now (restarting). */
  unavailable?: boolean
}

/** Where an API key comes from, in words. */
const KEY_SOURCE: Record<string, string> = {
  secret: 'Secrets store',
  env: 'Environment variable',
  config: 'Router config',
}

type Status = { label: string; tone: 'ok' | 'warn' | 'muted' }

function statusOf(
  provider: ProviderListEntry | undefined,
  unavailable: boolean | undefined,
  kind: ReturnType<typeof connectionKindOf>,
): Status {
  if (unavailable || provider?.available === false) {
    return { label: 'Not responding', tone: 'warn' }
  }
  if (provider?.credential_error) {
    return { label: 'Credential refused', tone: 'warn' }
  }
  if (kind === 'api' && provider?.configured === false) {
    return { label: 'Not set up', tone: 'muted' }
  }
  return { label: 'Connected', tone: 'ok' }
}

const STATUS_DOT: Record<Status['tone'], string> = {
  ok: 'bg-ok',
  warn: 'bg-warn',
  muted: 'bg-ink-faint',
}

/** One row of the details table: the label, the value, and a line under it
 *  that runs to the popover's edges. */
function Row({
  label,
  children,
  title,
}: {
  label: string
  children: ReactNode
  title?: string
}) {
  return (
    <div className="grid grid-cols-[7.5rem_minmax(0,1fr)] border-b border-edge px-2.5">
      <dt className="whitespace-nowrap py-2 text-ink-faint">{label}</dt>
      <dd
        title={title}
        className="flex min-w-0 items-center gap-1.5 py-2 text-ink"
      >
        {children}
      </dd>
    </div>
  )
}

/** How a provider signed in, when its account doesn't say. */
const METHOD_FALLBACK = {
  api: 'API key',
  subscription: 'Subscription',
  local: 'Runs on this machine',
} as const

/**
 * What a model runs on, as a table a person reads at a glance (the way
 * Claude Code's `/status` does): the model, its provider, how it signed in,
 * the account and email, the key and where it is stored, whether it
 * answers; then, for Claude Code, how much of the plan's limits is used,
 * and the way to the provider's settings or another account.
 */
export function ModelDetails({
  modelId,
  modelLabel,
  providerId,
  providerLabel,
  provider,
  account,
  unavailable,
  onNavigate,
}: ModelDetailsProps & { onNavigate?: () => void }) {
  useDateTimeFormat()
  const kind = connectionKindOf(providerId, provider, account)
  const status = statusOf(provider, unavailable, kind)
  const claudeCode = providerId === 'claude-code'
  const claude = useClaudeAccounts(
    claudeCode && getDefaultBackend().id === 'real',
  )
  const usage = claudeCode ? claude.account(account?.id)?.usage : null
  const now = Date.now()
  const resetText = (ms: number | null | undefined) =>
    ms ? ` · resets ${resetShort(ms, { now })}` : ''
  const keySource = provider?.credential_source
    ? KEY_SOURCE[provider.credential_source]
    : undefined

  return (
    <div data-model-details className="flex flex-col gap-3">
      <dl className="-mx-2.5 -mt-1 flex flex-col text-sm">
        <Row label="Model">
          <ModelMark
            modelId={modelId}
            modelLabel={modelLabel}
            providerIconSvg={provider?.icon_svg}
            providerLabel={providerLabel ?? modelLabel}
            providerId={providerId}
          />
          <span className="truncate">{modelLabel}</span>
        </Row>
        {providerLabel ? (
          <Row label="Provider">
            <span className="truncate">{providerLabel}</span>
          </Row>
        ) : null}
        <Row label="Login method" title={CONNECTION_DESCRIPTION[kind]}>
          <ConnectionIcon kind={kind} />
          <span className="truncate">
            {account?.method ?? METHOD_FALLBACK[kind]}
          </span>
        </Row>
        {claudeCode && account?.id ? (
          <Row label="Account">
            {account.color ? <AccountDot color={account.color} /> : null}
            <span className="truncate">{account.label}</span>
          </Row>
        ) : null}
        {account?.username ? (
          <Row label="Username">
            <span className="truncate">{account.username}</span>
          </Row>
        ) : null}
        {account?.email ? (
          <Row label="Email" title={account.email}>
            <span className="truncate">{account.email}</span>
          </Row>
        ) : null}
        {account?.organization ? (
          <Row label="Organization">
            <span className="truncate">{account.organization}</span>
          </Row>
        ) : null}
        {!account?.email && account?.detail ? (
          <Row label="Account ID" title={account.detail}>
            <span className="truncate font-mono text-xs">{account.detail}</span>
          </Row>
        ) : null}
        {kind === 'api' && account ? (
          <Row label="Key">
            <span className="truncate font-mono text-xs">{account.label}</span>
          </Row>
        ) : null}
        {kind === 'api' && keySource ? (
          <Row label="Stored in">
            <span className="truncate">{keySource}</span>
          </Row>
        ) : null}
        <Row label="Status">
          <span
            aria-hidden
            className={cn(
              'size-2 shrink-0 rounded-full',
              STATUS_DOT[status.tone],
            )}
          />
          <span className="truncate">{status.label}</span>
        </Row>
      </dl>

      <p className="text-xs text-ink-faint">
        {CONNECTION_DESCRIPTION[kind]}.
        {status.tone === 'warn' && unavailable
          ? ' The chat stays on this model until you pick another.'
          : ''}
      </p>

      {usage && (usage.fiveHour || usage.week) ? (
        <section aria-label="usage limits" className="flex flex-col gap-2">
          <span className="text-xs text-ink-faint">Usage limits</span>
          <UsageMeter
            label={`5 hours${resetText(usage.fiveHour?.resetsAtMs)}`}
            limit={usage.fiveHour}
          />
          <UsageMeter
            label={`This week${resetText(usage.week?.resetsAtMs)}`}
            limit={usage.week}
          />
        </section>
      ) : null}

      {providerId ? (
        <div className="-mx-2.5 -mb-2.5 flex flex-wrap items-center gap-1 border-t border-edge p-1.5">
          <Button
            type="button"
            variant="quiet"
            size="sm"
            onClick={() => {
              onNavigate?.()
              requestModelLibrary({ view: 'provider', providerId })
            }}
          >
            <Settings className="size-4" aria-hidden />
            Provider settings
          </Button>
          {claudeCode && account?.multiple ? (
            <Button
              type="button"
              variant="quiet"
              size="sm"
              onClick={() => {
                onNavigate?.()
                requestClaudeAccountsDialog('accounts')
              }}
            >
              <ArrowLeftRight className="size-4" aria-hidden />
              Switch account
            </Button>
          ) : null}
        </div>
      ) : null}
    </div>
  )
}

/**
 * The connection icon as a button of its own: a click opens the details.
 * `children` is what the button shows (the icon, the account dot).
 */
export function ModelDetailsPopover({
  children,
  className,
  align = 'end',
  size = 'xs',
  onLeave,
  ...details
}: ModelDetailsProps & {
  children: ReactNode
  className?: string
  align?: 'start' | 'center' | 'end'
  /** `icon-xs` for a lone glyph, `xs` when a label or a dot rides along. */
  size?: 'xs' | 'icon-xs'
  /** Hears that somebody goes on to the provider's settings or accounts. */
  onLeave?: () => void
}) {
  const [open, setOpen] = useState(false)
  const kind = connectionKindOf(
    details.providerId,
    details.provider,
    details.account,
  )
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        data-model-details-trigger
        aria-label={`${details.modelLabel} via ${details.providerLabel ?? 'its provider'}, ${CONNECTION_LABEL[kind]}: show details`}
        title="Connection details"
        render={
          <Button
            type="button"
            variant="quiet"
            size={size}
            className={className}
          />
        }
      >
        {children}
      </PopoverTrigger>
      <PopoverContent
        align={align}
        side="top"
        sideOffset={6}
        aria-label="model details"
        className="w-[min(22rem,calc(100vw-24px))]"
      >
        <ModelDetails
          {...details}
          onNavigate={() => {
            setOpen(false)
            onLeave?.()
          }}
        />
      </PopoverContent>
    </Popover>
  )
}
