import { Info } from '@iii-workers/icons'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { accountOf } from '@/lib/provider-accounts'
import { AccountDot } from '../AccountCard'
import { ModelDetailsPopover } from '../ModelDetailsPopover'
import {
  formatModelLabel,
  modelNameFromId,
  providerPresentationFor,
} from '../model-picker-presentation'
import type { PickerBridgeInput } from './use-picker-bridge'

/** Who serves the chosen model and how it is paid for: the picker's last line. */
export function ModelDetailsRow({
  value,
  options,
  harness,
  choice,
  loading,
  providers: ownProviders,
  onLeave,
}: PickerBridgeInput & {
  /** On the way to the provider's settings: the picker has to go too. */
  onLeave: () => void
}) {
  const ctx = useConversationsCtxOptional()
  const providers = ownProviders ?? ctx?.presentProviders ?? []
  const accounts = useModelAccounts(providers)
  const provider = providerPresentationFor(value ?? undefined, providers)
  const account = accountOf(accounts, provider.id)
  const runner = choice?.entries.find(({ id }) => id === harness)
  if (!value || !provider.id || runner?.capabilities.model === false)
    return null
  const selected = options.find((option) => option.id === value)
  return (
    <div className="flex items-center border-t border-edge px-1.5 py-1">
      <ModelDetailsPopover
        modelId={value}
        modelLabel={
          selected ? formatModelLabel(selected.label) : modelNameFromId(value)
        }
        providerId={provider.id}
        providerLabel={provider.label}
        provider={providers.find((one) => one.id === provider.id)}
        account={account}
        unavailable={!selected && !loading}
        align="start"
        onLeave={onLeave}
        className="min-w-0"
      >
        {/* Iconly's Info Circle stands its dot at the foot (a "!"):
            turned over it reads as the "i" of details. */}
        <Info className="size-4 rotate-180" aria-hidden />
        <span className="truncate">{provider.label ?? provider.id}</span>
        {account?.multiple && account.color ? (
          <AccountDot color={account.color} />
        ) : null}
      </ModelDetailsPopover>
    </div>
  )
}
