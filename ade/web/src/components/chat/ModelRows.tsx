import { Loader2, Plus, SearchX, TriangleAlert } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import { Skeleton } from '@/components/shadcn/skeleton'
import type { ProviderListEntry } from '@/lib/models-catalog'
import type { ProviderAccount } from '@/lib/provider-accounts'
import { connectionKindOf } from '@/lib/provider-connection'
import { cn } from '@/lib/utils'
import type {
  ModelOption,
  ReasoningEffortOption,
  SpeedLevel,
  SpeedOption,
  ThinkingLevel,
} from '@/types/chat'
import { AccountTag, ConnectionIcon } from './ModelIdentity'
import { modelFacts } from './model-picker-presentation'
import { ProviderIcon } from './ProviderIcon'
import { ReasoningEffortSlider } from './ReasoningEffortSlider'
import { SpeedControl } from './SpeedControl'

/*
 * The pieces the three model lists share: the phone's sheet
 * (`ModelPickerPanel`), the menu (`PinnedModelMenu`) and the library.
 */

/** `1M · $8 / $40` at the end of a catalog row. */
export function ModelFacts({
  option,
  providerId,
  provider,
  account,
  className,
}: {
  option: ModelOption
  providerId: string | null
  provider?: ProviderListEntry
  account?: ProviderAccount | null
  className?: string
}) {
  const facts = modelFacts(
    option,
    connectionKindOf(providerId, provider, account),
  )
  if (!facts) return null
  return (
    <span
      data-model-facts
      title={facts.spoken}
      className={cn(
        'shrink-0 whitespace-nowrap text-body text-ink-faint tabular-nums',
        className,
      )}
    >
      <span aria-hidden>{facts.short}</span>
      <span className="sr-only">{facts.spoken}</span>
    </span>
  )
}

/** Over a provider's models: who serves them, how it is paid for, whose
 *  account, and the way to its settings. */
export function ProviderHead({
  providerId,
  providerLabel,
  provider,
  account,
  onConfigure,
  noted = false,
  size = 'menu',
}: {
  providerId: string
  providerLabel: string
  provider?: ProviderListEntry
  account?: ProviderAccount | null
  onConfigure?: () => void
  /** What follows already says that the provider is not loaded. */
  noted?: boolean
  /** `touch`: a 44px row, its button under a thumb. `column`: over a column
   *  of the library, flush with its rows. */
  size?: 'menu' | 'column' | 'touch'
}) {
  const touch = size === 'touch'
  return (
    <div
      className={cn(
        'flex shrink-0 items-center gap-2',
        touch
          ? 'min-h-11 px-3 text-sm'
          : size === 'column'
            ? 'h-10 text-sm'
            : 'h-9 px-2 text-body',
      )}
    >
      <span className="flex min-w-0 items-center gap-1.5 text-ink-faint">
        <h3 className="flex shrink-0 items-center gap-2 font-normal">
          <ProviderIcon
            iconSvg={provider?.icon_svg}
            label={providerLabel}
            providerId={providerId}
          />
          {providerLabel}
        </h3>
        <ConnectionIcon
          kind={connectionKindOf(providerId, provider, account)}
        />
        {account?.multiple ? <AccountTag account={account} /> : null}
      </span>
      {provider?.available === false && !noted ? (
        <NeedsNote>Not loaded</NeedsNote>
      ) : null}
      {onConfigure ? (
        <Button
          type="button"
          variant="ghost"
          size={touch ? 'touch' : 'sm'}
          onClick={onConfigure}
          className={cn('ml-auto', touch ? '-mr-4' : '-mr-2')}
        >
          Configure
        </Button>
      ) : null}
    </div>
  )
}

/** In place of a provider's models when it lists none: why, and what to do. */
export function noModelsReason(
  providerId: string,
  provider: ProviderListEntry | undefined,
  { unavailable, configured }: { unavailable?: boolean; configured?: boolean },
): string {
  if (unavailable) return 'Provider not loaded.'
  if (provider?.credential_error) return provider.credential_error
  if (connectionKindOf(providerId, provider) === 'local') {
    return 'No models found. Start the server, then check it in Configure.'
  }
  return configured
    ? 'No models with this key. Configure to check it.'
    : 'No models available.'
}

/** Something a person has to see to, named beside what it is about. */
export function NeedsNote({
  children,
  className,
  ...data
}: {
  children: ReactNode
  className?: string
  [hook: `data-${string}`]: string | undefined
}) {
  return (
    <span
      {...data}
      className={cn(
        'flex shrink-0 items-center gap-1.5 whitespace-nowrap text-attention',
        className,
      )}
    >
      <TriangleAlert className="size-4 shrink-0" aria-hidden />
      {children}
    </span>
  )
}

/** The reasoning effort and the speed of the chosen model, at the foot of
 *  every list of models. */
export function ModelFoot({
  hasModel,
  efforts,
  thinkingLevel,
  onThinkingLevelChange,
  speeds,
  speed,
  onSpeedChange,
  disabled,
  className,
}: {
  hasModel: boolean
  /** The levels the chosen model offers; fewer than two = fixed. */
  efforts: ReasoningEffortOption[]
  thinkingLevel: ThinkingLevel
  onThinkingLevelChange: (next: ThinkingLevel) => void
  speeds: SpeedOption[]
  speed: SpeedLevel
  /** Absent hides the Fast row (pickers that configure no sends). */
  onSpeedChange?: (next: SpeedLevel) => void
  disabled?: boolean
  className?: string
}) {
  return (
    <div
      data-model-foot
      className={cn(
        'flex shrink-0 flex-col gap-2.5 border-t border-edge',
        className,
      )}
    >
      {hasModel && efforts.length > 1 ? (
        <ReasoningEffortSlider
          options={efforts}
          value={thinkingLevel}
          onChange={onThinkingLevelChange}
          disabled={disabled}
          layout="stacked"
        />
      ) : (
        <div className="flex min-h-6 items-baseline justify-between gap-3 text-sm">
          <span className="font-medium text-ink">Reasoning effort</span>
          <span className="text-ink-faint">
            {hasModel ? 'Fixed for this model' : 'Choose a model to adjust'}
          </span>
        </div>
      )}
      {hasModel && onSpeedChange && speeds.length > 0 ? (
        <SpeedControl
          speeds={speeds}
          value={speed}
          onChange={onSpeedChange}
          disabled={disabled}
          className="border-t border-edge pt-2.5"
        />
      ) : null}
    </div>
  )
}

/** The catalog is on its way: what is happening, over the rows' places. */
export function ModelsLoading() {
  return (
    <div role="status" className="flex flex-col gap-4 px-3 py-3">
      <span className="flex items-center gap-2 text-sm text-ink-faint">
        <Loader2 aria-hidden className="size-4 motion-safe:animate-spin" />
        Loading model catalog…
      </span>
      {['w-2/5', 'w-3/5', 'w-1/2', 'w-1/3'].map((width) => (
        <span key={width} aria-hidden className="flex items-center gap-3">
          <Skeleton className="size-4.5 shrink-0" />
          <span className={width}>
            <Skeleton className="h-3 w-full" />
          </span>
        </span>
      ))}
    </div>
  )
}

/** A search with nothing to show. */
export function NoModelMatches({
  query,
  what = 'model',
}: {
  query: string
  what?: string
}) {
  return (
    <div className="flex min-h-40 flex-1 flex-col items-center justify-center gap-3 px-6 py-8 text-center text-sm text-ink-faint">
      <SearchX className="size-6" aria-hidden />
      <p className="wrap-anywhere">
        No {what} matches “{query}”.
      </p>
    </div>
  )
}

/** No provider, so no model: the one thing to do about it. */
export function NoProviders({
  onAddProvider,
  disabled,
  size = 'touch',
}: {
  onAddProvider?: () => void
  disabled?: boolean
  size?: 'menu' | 'touch'
}) {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-1.5 px-6 py-10 text-center">
      <p className="text-base font-semibold text-ink">No providers yet</p>
      <p className="text-sm text-pretty text-ink-faint">
        {onAddProvider
          ? 'Add one from the registry to get models.'
          : 'No models are configured.'}
      </p>
      {onAddProvider ? (
        <Button
          type="button"
          size={size === 'touch' ? 'touch' : 'lg'}
          aria-label="Add a provider"
          disabled={disabled}
          onClick={onAddProvider}
          className={cn('mt-4', size === 'touch' && 'w-full max-w-80')}
        >
          <Plus aria-hidden data-icon="inline-start" />
          Add provider
        </Button>
      ) : null}
    </div>
  )
}
