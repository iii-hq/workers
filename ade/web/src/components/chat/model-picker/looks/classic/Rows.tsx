import { Check, ChevronRight, Star } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import { HarnessMark } from '../../../HarnessMark'
import { ConnectionIcon } from '../../../ModelIdentity'
import { ModelMark } from '../../../ModelMark'
import { providerForModel } from '../../../model-picker-presentation'
import { modelPickerModelKey } from '../../modelPickerKeys'
import { getDisplayModelName } from '../../providerIconUtils'
import { RowTooltip } from '../../RowTooltip'
import { ComboboxItem } from '../../ui/combobox'
import type { ModelRowProps, PickerRow } from '../../use-picker'
import { Grip } from './Grip'

// viewport: phone chrome — the max-sm utilities here are the console's
// phone-vs-desktop presentation (what a narrow row leaves out), not pane
// layout; see viewport-breakpoint-conformance.test.ts.

const ROW =
  'group h-10 w-full min-w-0! cursor-pointer rounded-md py-0 pr-2 pl-0 text-ink data-highlighted:bg-surface-hover not-data-disabled:hover:bg-surface-hover data-disabled:opacity-40'
/** As wide as the grip, so that every logo stands in one column. */
const INDENT = '-mr-2 size-8 shrink-0'

function ModelRow(
  props: ModelRowProps & { index: number; isSearching: boolean },
) {
  const { model } = props
  const name = getDisplayModelName(model)
  const maker =
    model.provider ?? (props.showSubProvider ? model.subProvider : undefined)
  const star = props.isFavorite ? 'Remove star' : 'Star'
  const row = (
    <ComboboxItem
      index={props.index}
      value={modelPickerModelKey(model.instanceId, model.slug)}
      disabled={Boolean(props.disabledReason)}
      data-model-option={model.slug}
      className={cn(
        ROW,
        props.isSelected &&
          'bg-surface-selected not-data-disabled:hover:bg-surface-selected data-highlighted:bg-surface-active',
        props.disabledReason &&
          'data-disabled:pointer-events-auto data-disabled:cursor-not-allowed',
      )}
    >
      {props.onMove ? (
        <Grip label={name} onMove={props.onMove} />
      ) : (
        <span className={INDENT} aria-hidden />
      )}
      {props.isSearching || model.isFixed ? (
        <HarnessMark harness={model.entry.harness} className="size-4" />
      ) : (
        <ModelMark
          modelId={model.slug}
          modelLabel={model.name}
          providerId={providerForModel(model.slug)}
          providerLabel={model.provider ?? model.entry.displayName}
          className="size-4"
        />
      )}
      <span className="min-w-0 shrink-0 max-w-full truncate" title={name}>
        {name}
        <span className="sr-only">, {model.entry.displayName}</span>
      </span>
      {maker ? (
        <span
          data-model-provider
          className="min-w-0 truncate text-ink-faint"
        >
          {maker}
        </span>
      ) : null}
      {model.paidBy ? (
        <ConnectionIcon kind={model.paidBy} className="max-sm:hidden" />
      ) : null}
      {model.badge === 'new' ? <Word>New</Word> : null}
      {model.isUnavailable ? (
        <span className="shrink-0 text-warn">Unavailable</span>
      ) : null}
      <span className="ml-auto flex shrink-0 items-center gap-1">
        {model.isFixed ? null : (
          <RowTooltip
            render={
              <Button
                size="icon-xs"
                variant="quiet"
                disabled={Boolean(props.disabledReason)}
                data-model-star={props.isFavorite ? 'on' : 'off'}
                aria-label={`${star}: ${name}`}
                onClick={(event) => {
                  event.stopPropagation()
                  props.onToggleFavorite(model.instanceId, model.slug)
                }}
                onKeyDown={(event) => {
                  if (event.key !== 'Escape') event.stopPropagation()
                }}
              />
            }
            label={star}
          >
            <Star
              className={cn(
                'size-4 opacity-0 group-hover:opacity-100 group-data-highlighted:opacity-100 in-focus-visible:opacity-100 pointer-coarse:opacity-100',
                !props.isFavorite &&
                  '[&_path]:fill-none [&_path]:stroke-current [&_path]:stroke-2',
              )}
            />
          </RowTooltip>
        )}
        {props.startsAt ? (
          // A narrow row names only a level that was chosen.
          <Word className={props.startsAt === 'Default' && 'max-sm:hidden'}>
            {props.startsAt}
          </Word>
        ) : null}
        <span className="flex size-6 items-center justify-center">
          {props.isSelected ? <Check aria-hidden className="size-4" /> : null}
        </span>
      </span>
    </ComboboxItem>
  )
  if (!props.disabledReason) return row
  return <RowTooltip render={row} label={props.disabledReason} side="left" />
}

function Word(props: { children: ReactNode; className?: string | false }) {
  return (
    <span className={cn('shrink-0 text-ink-faint', props.className)}>
      {props.children}
    </span>
  )
}

/** A row that opens and closes a part of the list. */
function FoldRow(props: {
  index: number
  rowKey: string
  title: string
  count?: number
  isExpanded: boolean
  reason?: string | undefined
}) {
  return (
    <ComboboxItem
      index={props.index}
      value={props.rowKey}
      disabled={props.reason !== undefined}
      aria-expanded={props.reason === undefined ? props.isExpanded : undefined}
      className="h-9 w-full cursor-pointer rounded-none border-t border-edge px-2 text-xs font-medium text-ink-faint not-data-disabled:hover:text-ink data-highlighted:text-ink"
    >
      <ChevronRight
        aria-hidden
        className={cn(
          'size-4 transition-transform motion-reduce:transition-none',
          props.isExpanded && 'rotate-90',
        )}
      />
      <span className="min-w-0 flex-1 truncate text-left">
        {props.title}
        {props.reason ? `: ${props.reason}` : null}
      </span>
      {props.count === undefined ? null : (
        <span className="tabular-nums">{props.count}</span>
      )}
    </ComboboxItem>
  )
}

export function Row({
  row,
  index,
  isSearching,
}: {
  row: PickerRow | null
  index: number
  isSearching: boolean
}) {
  switch (row?.kind) {
    case 'model':
      return <ModelRow {...row} index={index} isSearching={isSearching} />
    case 'all':
      return (
        <FoldRow
          index={index}
          rowKey={row.key}
          title="All models"
          count={row.count}
          isExpanded={row.isExpanded}
        />
      )
    case 'older':
      return (
        <FoldRow
          index={index}
          rowKey={row.key}
          title="Older models"
          isExpanded={row.isExpanded}
        />
      )
    case 'section':
      return (
        <FoldRow
          index={index}
          rowKey={row.section.key}
          title={row.section.name}
          count={row.section.count}
          isExpanded={row.section.isExpanded}
          reason={row.section.unavailableReason}
        />
      )
    default:
      return null
  }
}
