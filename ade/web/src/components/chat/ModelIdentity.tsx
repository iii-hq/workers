import { KeyRound, Laptop, UserRound } from '@iii-workers/icons'
import { PrivateText } from '@/components/ui/PrivateText'
import type { ProviderListEntry } from '@/lib/models-catalog'
import type { ProviderAccount } from '@/lib/provider-accounts'
import {
  CONNECTION_DESCRIPTION,
  CONNECTION_LABEL,
  type ConnectionKind,
  connectionKindOf,
} from '@/lib/provider-connection'
import { cn } from '@/lib/utils'
import { AccountDot } from './AccountCard'

const CONNECTION_ICON = {
  api: KeyRound,
  subscription: UserRound,
  local: Laptop,
} as const

/**
 * How a provider is paid for, as one small glyph: a key for an API key
 * (billed per request), a person for a subscription (your plan), a laptop
 * for a model on this machine. The word is in the tooltip and for screen
 * readers, so a row stays one line.
 */
export function ConnectionIcon({
  kind,
  className,
}: {
  kind: ConnectionKind
  className?: string
}) {
  const Icon = CONNECTION_ICON[kind]
  return (
    <span
      data-connection-kind={kind}
      title={`${CONNECTION_LABEL[kind]}: ${CONNECTION_DESCRIPTION[kind]}`}
      className={cn('inline-flex shrink-0 items-center', className)}
    >
      <Icon aria-hidden className="size-4 text-ink-faint" />
      <span className="sr-only">{CONNECTION_LABEL[kind]}</span>
    </span>
  )
}

/** The account a provider runs on: its colour dot (Claude Code) and name. */
export function AccountTag({
  account,
  nested = true,
  className,
}: {
  account: ProviderAccount | null
  /** In a button, as on a model's row; see `PrivateText`. */
  nested?: boolean
  className?: string
}) {
  if (!account) return null
  return (
    <span
      data-model-account
      title={account.title}
      className={cn(
        'inline-flex min-w-0 items-center gap-1.5 text-ink-faint',
        className,
      )}
    >
      {account.color ? <AccountDot color={account.color} /> : null}
      {account.personal ? (
        <PrivateText
          nested={nested}
          value={account.label}
          what={account.personal}
        />
      ) : (
        <span className="min-w-0 truncate">{account.label}</span>
      )}
    </span>
  )
}

/** The whole identity in words: `GPT-5 · Codex · Subscription · account a1b2…`. */
export function modelIdentityTitle(args: {
  modelLabel: string
  providerLabel: string | null
  kind: ConnectionKind
  account: ProviderAccount | null
}): string {
  const connection = CONNECTION_LABEL[args.kind]
  const account = args.account?.title
  // `API key sk-…a1b2` already says how it is paid for.
  return [
    args.modelLabel,
    args.providerLabel,
    account?.startsWith(connection) ? null : connection,
    account,
  ]
    .filter(Boolean)
    .join(' · ')
}

/**
 * What follows a model's name on every row: who serves it, how it is paid
 * for and — when the provider has several — which account. GPT-5.5 through
 * OpenAI (an API key) and through Codex (the subscription) read as two.
 * The provider name never truncates; the account gives way first.
 */
export function ModelIdentityMeta({
  providerId,
  providerLabel,
  provider,
  account,
  showAccount,
  accountStyle = 'tag',
  className,
}: {
  providerId: string | null
  providerLabel: string | null
  provider?: ProviderListEntry
  account?: ProviderAccount | null
  /** Name the account; defaults to providers with several accounts. */
  showAccount?: boolean
  /** `dot`: the account's colour alone (its name in the tooltip), for a
   *  narrow row where the model's name needs the room. */
  accountStyle?: 'tag' | 'dot'
  className?: string
}) {
  if (!providerId && !providerLabel) return null
  const kind = connectionKindOf(providerId, provider, account)
  const named = account && (showAccount ?? account.multiple)
  return (
    <span
      data-model-identity
      className={cn('inline-flex min-w-0 items-center gap-1.5', className)}
    >
      {providerLabel ? (
        <span
          data-model-provider
          className="shrink-0 whitespace-nowrap text-ink-faint"
        >
          {providerLabel}
        </span>
      ) : null}
      <ConnectionIcon kind={kind} />
      {named && accountStyle === 'dot' && account.color ? (
        <span
          data-model-account
          title={account.title}
          className="inline-flex shrink-0 items-center"
        >
          <AccountDot color={account.color} />
          <span className="sr-only">{account.label}</span>
        </span>
      ) : named ? (
        <AccountTag account={account} className="max-w-32" />
      ) : null}
    </span>
  )
}
