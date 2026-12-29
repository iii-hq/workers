/**
 * One model in the picker: logo, name, what is to know of it, star and number.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 4deac15de1a),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Star as StarIcon } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import { Kbd } from '@/components/ui/Kbd'
import { matchesKeybinding } from '@/lib/keybindings/registry'
import { cn } from '@/lib/utils'
import { HarnessMark } from '../HarnessMark'
import { ModelMark } from '../ModelMark'
import { providerForModel } from '../model-picker-presentation'
import type { ModelPickerItem } from './lib/picker-rows'
import type { ProviderInstanceId } from './lib/types'
import { modelPickerModelKey } from './modelPickerKeys'
import { getDisplayModelName } from './providerIconUtils'
import { RowTooltip } from './RowTooltip'
import { ComboboxItem } from './ui/combobox'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

/** The console's star is a solid one: only a starred model's stays so. */
export const STAR_OUTLINE =
  '[&_path]:fill-none [&_path]:stroke-current [&_path]:stroke-2'

const SHOWN_ON_ROW =
  'opacity-0 group-hover:opacity-100 group-data-highlighted:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100'

function RowWord({ children }: { children: ReactNode }) {
  return (
    <span data-line-end className="shrink-0 text-xs text-ink-faint">
      {children}
    </span>
  )
}

export function ModelListRow(props: {
  index: number
  model: ModelPickerItem
  /** Off under a heading that already names the model's provider. */
  showSubProvider: boolean
  isFavorite: boolean
  /** Rows of several harnesses: the logo says which. */
  mixed: boolean
  isSelected: boolean
  /** The chat's own, which the line runs through. */
  isActive: boolean
  jumpLabel: string | null
  disabledReason: string | null
  onToggleFavorite: (instanceId: ProviderInstanceId, slug: string) => void
}) {
  const { model } = props
  const name = getDisplayModelName(model)
  const starLabel = props.isFavorite ? 'Remove star' : 'Star'
  const star = model.isFixed ? null : (
          <RowTooltip
            render={
              <Button
                size="icon-xs"
                variant="quiet"
                onClick={(event) => {
                  event.stopPropagation()
                  props.onToggleFavorite(model.instanceId, model.slug)
                }}
                onKeyDown={(event) => {
                  if (
                    event.key !== 'Escape' &&
                    !matchesKeybinding('palette.toggle', event.nativeEvent)
                  )
                    event.stopPropagation()
                }}
                disabled={Boolean(props.disabledReason)}
                data-model-star={props.isFavorite ? 'on' : 'off'}
                className={cn(
                  'shrink-0',
                  // The line goes behind it.
                  props.isActive && 'bg-popover',
                  !props.isFavorite && 'absolute right-0',
                  !props.isFavorite && SHOWN_ON_ROW,
                )}
                aria-label={`${starLabel}: ${name}`}
              />
            }
            label={starLabel}
          >
            <StarIcon
              className={cn('size-3.5', !props.isFavorite && STAR_OUTLINE)}
            />
          </RowTooltip>
          )
  const row = (
    <ComboboxItem
      selectedFill={false}
      index={props.index}
      value={modelPickerModelKey(model.instanceId, model.slug)}
      disabled={Boolean(props.disabledReason)}
      data-model-option={model.slug}
      data-line-of={model.instanceId}
      data-line-model={props.isActive ? 'set' : undefined}
      className={cn(
        'group relative w-full min-w-0! max-w-full cursor-pointer',
        props.isSelected && 'text-ink',
        props.disabledReason &&
          'data-disabled:pointer-events-auto data-disabled:cursor-not-allowed',
      )}
    >
      {/* The column beside it names the harness, and among several the logo does;
          only a model's own provider needs a second line. */}
      <span data-line-start className="flex shrink-0">
        {props.mixed || model.isFixed ? (
          <HarnessMark harness={model.entry.harness} className="size-4" />
        ) : (
          <ModelMark
            modelId={model.slug}
            modelLabel={model.name}
            providerId={providerForModel(model.slug)}
            providerLabel={model.subProvider ?? model.entry.displayName}
            className="size-4"
          />
        )}
      </span>
      <div className="min-w-0 flex-1 text-left">
        <div className="flex min-w-0 items-center gap-1.5">
          <div
            data-line-end
            className={cn(
              'line-clamp-2 min-w-0 text-sm leading-snug wrap-break-word',
              props.isSelected ? 'font-medium' : 'font-normal',
            )}
            // Names the row in full on hover only when it is cut off.
            onPointerEnter={(event) => {
              const element = event.currentTarget
              element.title =
                element.scrollHeight > element.clientHeight ? name : ''
            }}
          >
            {name}
            {/* The logo is decorative, so name the harness for screen readers. */}
            <span className="sr-only">
              , {model.entry.displayName}
              {model.subProvider && !props.showSubProvider
                ? `, ${model.subProvider}`
                : null}
            </span>
          </div>
          {model.badge === 'new' ? (
            <RowWord>
              New<span className="sr-only"> model</span>
            </RowWord>
          ) : null}
          {model.isUnavailable ? <RowWord>Unavailable</RowWord> : null}
        </div>
        {model.subProvider && props.showSubProvider ? (
          <div
            dir="auto"
            data-model-provider
            className="truncate text-xs leading-snug text-ink-faint"
          >
            {model.subProvider}
          </div>
        ) : null}
      </div>

      {/* The number makes room for the star of the row one is on. */}
      <span className="relative flex min-h-6 min-w-6 shrink-0 items-center justify-end gap-0.5">
        {star}
        {props.jumpLabel ? (
          <Kbd
            aria-hidden
            className={cn(
              // The star may lie under it.
              'pointer-events-none max-sm:hidden pointer-coarse:hidden',
              // The line passes there.
              props.isActive && 'invisible',
              !model.isFixed &&
                !props.isFavorite &&
                'group-hover:opacity-0 group-data-highlighted:opacity-0',
            )}
          >
            {props.jumpLabel}
          </Kbd>
        ) : null}
      </span>
    </ComboboxItem>
  )

  if (!props.disabledReason) return row
  return <RowTooltip render={row} label={props.disabledReason} side="left" />
}
