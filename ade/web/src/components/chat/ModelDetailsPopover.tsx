import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { type ReactNode, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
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
import { NeedsNote } from './ModelRows'

// viewport: phone chrome — the sm utilities here are the console's
// phone-vs-desktop presentation (44px rows, 16px text, side-by-side
// actions), not pane layout; see viewport-breakpoint-conformance.test.ts.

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

/** One row of the details: the label, the value, and a line under it. */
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
    <div className="flex min-h-9 items-center gap-3 border-b border-edge last:border-b-0 max-sm:min-h-11">
      <dt className="w-26 shrink-0 whitespace-nowrap text-sm text-ink-faint">
        {label}
      </dt>
      <dd
        title={title}
        className="flex min-w-0 flex-1 items-center gap-2 text-sm text-ink max-sm:text-base"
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
 * and the way to the provider's settings or another account. `page`: a page
 * of the model sheet, whose title is the model and whose settings open as
 * its next page (`onConfigureProvider`).
 */
export function ModelDetails({
  modelId,
  modelLabel,
  providerId,
  providerLabel,
  provider,
  account,
  unavailable,
  page = false,
  onNavigate,
  onConfigureProvider,
}: ModelDetailsProps & {
  page?: boolean
  onNavigate?: () => void
  onConfigureProvider?: (providerId: string) => void
}) {
  useDateTimeFormat()
  const kind = connectionKindOf(providerId, provider, account)
  const status = statusOf(provider, unavailable, kind)
  const size = useMediaQuery(MOBILE_LAYOUT_QUERY) ? 'touch' : 'default'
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
    <div
      data-model-details
      className={cn(
        'flex min-h-0 flex-col gap-3',
        page ? 'overflow-y-auto overscroll-contain px-4 pb-1' : 'p-1',
      )}
    >
      <dl className="flex flex-col">
        {page ? null : (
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
        )}
        {providerLabel ? (
          <Row label="Provider">
            {page ? (
              <ModelMark
                modelId={modelId}
                modelLabel={modelLabel}
                providerIconSvg={provider?.icon_svg}
                providerLabel={providerLabel}
                providerId={providerId}
              />
            ) : null}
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
            <span className="truncate font-mono text-body">
              {account.detail}
            </span>
          </Row>
        ) : null}
        {kind === 'api' && account ? (
          <Row label="Key">
            <span className="truncate font-mono text-body">
              {account.label}
            </span>
          </Row>
        ) : null}
        {kind === 'api' && keySource ? (
          <Row label="Stored in">
            <span className="truncate">{keySource}</span>
          </Row>
        ) : null}
        <Row label="Status">
          {status.tone === 'warn' ? (
            <NeedsNote>{status.label}</NeedsNote>
          ) : (
            <span
              className={cn(
                'flex items-center gap-2',
                status.tone === 'ok' ? 'text-ok' : 'text-ink-faint',
              )}
            >
              <span
                aria-hidden
                className="size-2 shrink-0 rounded-full bg-current"
              />
              {status.label}
            </span>
          )}
        </Row>
      </dl>

      <p className="text-body text-pretty text-ink-faint">
        {CONNECTION_DESCRIPTION[kind]}.
        {status.tone === 'warn' && unavailable
          ? ' The chat stays on this model until you pick another.'
          : ''}
      </p>

      {usage && (usage.fiveHour || usage.week) ? (
        <section aria-label="usage limits" className="flex flex-col gap-2">
          <span className="text-sm font-medium text-ink">Usage limits</span>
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
        <div className="grid auto-cols-fr grid-flow-col gap-2 pt-1">
          <Button
            type="button"
            variant="secondary"
            size={size}
            onClick={() => {
              if (onConfigureProvider) {
                onConfigureProvider(providerId)
                return
              }
              onNavigate?.()
              requestModelLibrary({ view: 'provider', providerId })
            }}
          >
            Provider settings
          </Button>
          {claudeCode && account?.multiple ? (
            <Button
              type="button"
              variant="secondary"
              size={size}
              onClick={() => {
                onNavigate?.()
                requestClaudeAccountsDialog('accounts')
              }}
            >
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
  ...details
}: ModelDetailsProps & {
  children: ReactNode
  className?: string
  align?: 'start' | 'center' | 'end'
  /** `icon-xs` for a lone glyph, `xs` when a label or a dot rides along. */
  size?: 'xs' | 'icon-xs'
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
        <ModelDetails {...details} onNavigate={() => setOpen(false)} />
      </PopoverContent>
    </Popover>
  )
}
