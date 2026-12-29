/**
 * One model in the picker: logo, name, check mark, badges, star and number.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 4deac15de1a),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Check as CheckIcon, Star as StarIcon } from '@iii-workers/icons'
import { Badge } from '@/components/shadcn/badge'
import { Button } from '@/components/shadcn/button'
import { Kbd } from '@/components/ui/Kbd'
import { matchesKeybinding } from '@/lib/keybindings/registry'
import { cn } from '@/lib/utils'
import { HarnessMark } from '../HarnessMark'
import type { ModelPickerItem } from './lib/picker-rows'
import type { ProviderInstanceId } from './lib/types'
import { modelPickerModelKey } from './modelPickerKeys'
import { getDisplayModelName } from './providerIconUtils'
import { RowTooltip } from './RowTooltip'
import { ComboboxItem } from './ui/combobox'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

export function ModelListRow(props: {
  index: number
  model: ModelPickerItem
  /** Off under a heading that already names the model's provider. */
  showSubProvider: boolean
  isFavorite: boolean
  /** In Favorites every row is starred, so the star shows only on hover. */
  favoriteStarOnHover: boolean
  isSelected: boolean
  jumpLabel: string | null
  disabledReason: string | null
  onToggleFavorite: (instanceId: ProviderInstanceId, slug: string) => void
}) {
  const { model } = props
  const name = getDisplayModelName(model)
  const starLabel = props.isFavorite
    ? 'Remove from favorites'
    : 'Add to favorites'
  const row = (
    <ComboboxItem
      selectedFill={false}
      index={props.index}
      value={modelPickerModelKey(model.instanceId, model.slug)}
      disabled={Boolean(props.disabledReason)}
      data-model-option={model.slug}
      className={cn(
        'group relative w-full min-w-0! max-w-full cursor-pointer',
        props.disabledReason &&
          'data-disabled:pointer-events-auto data-disabled:cursor-not-allowed',
      )}
    >
      {/* The logo names the harness; only a model's own provider needs a second line. */}
      <HarnessMark harness={model.entry.harness} className="size-4" />
      <div className="min-w-0 flex-1 text-left">
        <div className="flex min-w-0 items-center gap-2">
          <div
            className="line-clamp-2 min-w-0 text-sm font-normal leading-snug wrap-break-word"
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
          {props.isSelected ? (
            <CheckIcon className="size-3.5 shrink-0" aria-hidden />
          ) : null}
          {model.badge === 'new' ? (
            <Badge variant="secondary">
              New<span className="sr-only"> model</span>
            </Badge>
          ) : null}
          {model.isUnavailable ? (
            <Badge variant="outline">Unavailable</Badge>
          ) : null}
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

      <div className="flex shrink-0 items-center gap-1.5">
        {model.isFixed ? null : (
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
                aria-label={`${starLabel}: ${name}`}
              />
            }
            label={starLabel}
          >
            <StarIcon
              className={cn(
                'size-3.5 sm:size-3',
                // The console's star is a solid one: only a favorite's stays so.
                props.isFavorite
                  ? 'text-warn'
                  : '[&_path]:fill-none [&_path]:stroke-current [&_path]:stroke-2',
                (!props.isFavorite || props.favoriteStarOnHover) &&
                  'opacity-0 group-hover:opacity-100 group-data-highlighted:opacity-100 in-focus-visible:opacity-100 pointer-coarse:opacity-100',
              )}
            />
          </RowTooltip>
        )}
        {props.jumpLabel ? (
          <Kbd aria-hidden className="pointer-coarse:hidden">
            {props.jumpLabel}
          </Kbd>
        ) : null}
      </div>
    </ComboboxItem>
  )

  if (!props.disabledReason) return row
  return <RowTooltip render={row} label={props.disabledReason} side="left" />
}
