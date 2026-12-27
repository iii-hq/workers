import { Info, RefreshCw } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { bindingMatchesEvent } from '@/lib/keybindings/bindings'
import { accountOf } from '@/lib/provider-accounts'
import { cn } from '@/lib/utils'
import { DEFAULT_SPEED } from '@/types/chat'
import { AccountDot } from './AccountCard'
import { ModelDetailsPopover } from './ModelDetailsPopover'
import { DockedModelPicker } from './model-picker/DockedModelPicker'
import { toggledFast } from './model-picker/lib/iii-models'
import { ProviderModelPicker } from './model-picker/ProviderModelPicker'
import type { ModelPickerAutomatic } from './model-picker/types'
import {
  type PickerBridgeInput,
  usePickerBridge,
} from './model-picker/use-picker-bridge'
import {
  formatModelLabel,
  modelNameFromId,
  providerPresentationFor,
} from './model-picker-presentation'
import { TOGGLE_FAST_BINDING } from './speed'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

export type { ModelPickerAutomatic }

export interface ModelPickerProps extends PickerBridgeInput {
  /** The same as `lockedReason` for the moment only: a turn runs. */
  pausedReason?: string | null
  /** Incremented by a parent CTA to open this picker when its trigger is visible. */
  openRequest?: number
  /** What such an opening searches for; empty shows the list. */
  openQuery?: string
  disabled?: boolean
  showRefresh?: boolean
  /** Copy shown when models exist but this optional field has no selection. */
  placeholder?: string
  className?: string
  /** Styling hook for compact placements such as the chat composer. */
  triggerClassName?: string
  /** `subtle` is the composer's quiet button; the default fills a form's row. */
  triggerAppearance?: 'default' | 'subtle'
}

/**
 * The console's model picker: T3 Code's, on iii's harnesses and models
 * (`model-picker/`). Pages of workers draw it too, for a field that stores a
 * model.
 */
export function ModelPicker({
  pausedReason = null,
  openRequest,
  openQuery = '',
  disabled = false,
  showRefresh = true,
  placeholder = 'Choose model',
  className,
  triggerClassName,
  triggerAppearance = 'default',
  ...input
}: ModelPickerProps) {
  const { value, options, loading = false, automatic, choice } = input
  const ctx = useConversationsCtxOptional()
  const [open, setOpen] = useState(false)
  /** The words of the request it was opened by; none when opened by hand. */
  const [asked, setAsked] = useState({ query: '', at: 0 })
  const anchorRef = useRef<HTMLSpanElement>(null)
  const pickerDisabled = disabled || (loading && !choice)
  const lockedReason = input.lockedReason ?? pausedReason
  const { picker, logo, suffix, detail, several } = usePickerBridge(
    { ...input, lockedReason },
    { open, onClose: () => setOpen(false) },
  )

  const changeOpen = (next: boolean) => {
    if (next) choice?.onOpen()
    setOpen(next)
  }
  const openPicker = useRef(() => {})
  useEffect(() => {
    openPicker.current = () => {
      setAsked(({ at }) => ({ query: openQuery.trim(), at: at + 1 }))
      changeOpen(true)
    }
  })
  const consumedOpenRequest = useRef(openRequest)
  useEffect(() => {
    if (
      openRequest === undefined ||
      consumedOpenRequest.current === openRequest
    )
      return
    consumedOpenRequest.current = openRequest
    if (pickerDisabled || anchorRef.current?.getClientRects().length === 0)
      return
    openPicker.current()
  }, [openRequest, pickerDisabled])
  useEffect(() => {
    if (pickerDisabled) setOpen(false)
  }, [pickerDisabled])

  const selected = options.find((option) => option.id === value)
  const providers = input.providers ?? ctx?.presentProviders ?? []
  const accounts = useModelAccounts(providers)
  const provider = providerPresentationFor(value ?? undefined, providers)
  const account = accountOf(accounts, provider.id)
  const accountColor = account?.multiple ? account.color : undefined
  const runner = choice?.entries.find(({ id }) => id === input.harness)
  const ownsModel = runner !== undefined && !runner.capabilities.model
  const triggerLabel =
    ownsModel || value !== null
      ? undefined
      : automatic
        ? automatic.label
        : loading
          ? 'Loading…'
          : options.length > 0
            ? placeholder
            : 'No models'

  return (
    <span
      ref={anchorRef}
      className={cn('flex min-w-0 items-center', className)}
      onKeyDownCapture={(event) => {
        // The composer hears ⌘⇧E in its pane only; the open popup is outside it,
        // and its search keeps every key it is given.
        if (!open || !bindingMatchesEvent(TOGGLE_FAST_BINDING, event)) return
        if (lockedReason || input.switching) return
        const next = toggledFast(selected, {
          speed: input.speed ?? DEFAULT_SPEED,
          modelOptions: input.modelOptions,
        })
        const change =
          next &&
          ('speed' in next ? input.onSpeedChange : input.onModelOptionsChange)
        if (!next || !change) return
        event.preventDefault()
        event.stopPropagation()
        if ('speed' in next) input.onSpeedChange?.(next.speed)
        else input.onModelOptionsChange?.(next.modelOptions)
      }}
    >
      <ProviderModelPicker
        {...picker}
        open={open}
        onOpenChange={(next) => {
          setAsked(({ at }) => ({ query: '', at }))
          changeOpen(next)
        }}
        initialQuery={asked.query}
        openedAt={asked.at}
        disabled={pickerDisabled}
        lockedReason={lockedReason}
        triggerLabel={triggerLabel}
        modelLogo={logo}
        triggerSuffix={suffix}
        triggerDetail={detail}
        several={several}
        triggerClassName={cn(
          triggerAppearance === 'default' && 'h-9 w-full flex-1 px-3',
          triggerClassName,
        )}
      />
      {triggerAppearance === 'subtle' &&
      value &&
      provider.id &&
      !ownsModel &&
      !several ? (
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
          size={accountColor ? 'xs' : 'icon-xs'}
          className="ml-0.5"
        >
          {/* Iconly's Info Circle stands its dot at the foot (a "!"):
              turned over it reads as the "i" of details. */}
          <Info className="size-4 rotate-180" aria-hidden />
          {accountColor ? <AccountDot color={accountColor} /> : null}
        </ModelDetailsPopover>
      ) : null}
      {ctx && showRefresh ? (
        <IconButton
          label="refresh model list"
          tooltip="Refresh model list from providers"
          size="lg"
          disabled={ctx.refreshingModels || disabled}
          onClick={() => void ctx.refreshModels()}
          className="max-sm:size-control-touch"
        >
          <RefreshCw
            className={cn(
              'size-4 shrink-0',
              ctx.refreshingModels && 'animate-spin',
            )}
            aria-hidden
          />
        </IconButton>
      ) : null}
    </span>
  )
}

/** The picker without a button of its own: a page of the phone's chat settings. */
export function ModelPickerPanel({
  onClose,
  className,
  ...input
}: PickerBridgeInput & { onClose: () => void; className?: string }) {
  const searchInputRef = useRef<HTMLInputElement>(null)
  const { picker } = usePickerBridge(input, { open: true, onClose })
  const selected = input.options.find((option) => option.id === input.value)
  return (
    <DockedModelPicker
      {...picker}
      searchInputRef={searchInputRef}
      onRequestClose={onClose}
      modelLabel={selected ? formatModelLabel(selected.label) : ''}
      className={cn('min-h-0 flex-1', className)}
    />
  )
}
