import { Combobox as ComboboxPrimitive } from '@base-ui/react/combobox'
import { Toolbar } from '@base-ui/react/toolbar'
import { Check, Plus } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import { ConnectionIcon } from '../../../ModelIdentity'
import { ModelMark } from '../../../ModelMark'
import { providerForModel } from '../../../model-picker-presentation'
import { ProviderIcon } from '../../../ProviderIcon'
import { ModelPickerList } from '../../ModelPickerList'
import { ModelPickerProviderNotices } from '../../ModelPickerProviderNotices'
import { modelPickerModelKey } from '../../modelPickerKeys'
import { getDisplayModelName } from '../../providerIconUtils'
import { ComboboxItem } from '../../ui/combobox'
import type { ModelRowProps, Picker, ProviderHeading } from '../../use-picker'
import type { PickerLook } from '../look'
import { keepTyped } from './keep-typed'
import { LastLine } from './LastLine'
import { itemsOf } from './Rail'
import { Row } from './Rows'

const showWhole = (button: HTMLElement | null) =>
  button?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' })

/** Who runs the chat, by name: a finger can't ask a logo what it is. */
function Runners({
  harnesses,
}: {
  harnesses: NonNullable<Picker['harnesses']>
}) {
  return (
    <Toolbar.Root
      data-model-picker-sidebar="true"
      aria-label="Harnesses"
      className="flex shrink-0 gap-1 overflow-x-auto px-3 pb-2 [scrollbar-width:none]"
    >
      {itemsOf(harnesses).map((item) => {
        const isOpen = harnesses.selectedInstanceId === item.id
        return (
          <Toolbar.Button
            key={item.id}
            // The last of many starts out of sight.
            ref={isOpen ? showWhole : undefined}
            type="button"
            data-model-picker-provider={item.id}
            aria-pressed={isOpen}
            aria-label={item.name}
            disabled={item.isOff}
            onClick={() => harnesses.onSelectInstance(item.id)}
            className={cn(
              'flex h-11 shrink-0 cursor-pointer items-center gap-2 rounded-md px-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50',
              isOpen
                ? 'bg-surface-selected font-medium text-ink'
                : 'text-ink-faint',
              item.isOff && 'opacity-40',
            )}
          >
            {item.mark}
            {item.isOff ? item.name : item.title}
          </Toolbar.Button>
        )
      })}
    </Toolbar.Root>
  )
}

function Heading({ id, name, iconSvg, onConfigure }: ProviderHeading) {
  return (
    <div
      data-provider-group={name}
      className="flex h-9 items-center justify-between gap-3 px-2 pt-1"
    >
      <h3 className="flex min-w-0 items-center gap-2 text-xs font-medium text-ink-faint">
        <ProviderIcon iconSvg={iconSvg} label={name} providerId={id} />
        <span className="min-w-0 truncate">{name}</span>
      </h3>
      {onConfigure ? (
        <Button
          type="button"
          variant="quiet"
          size="xs"
          onClick={onConfigure}
          onKeyDown={keepTyped}
          className="-mr-2"
        >
          Configure
        </Button>
      ) : null}
    </div>
  )
}

function ModelRow(
  props: ModelRowProps & { index: number; reasonForAll: string | null },
) {
  const { model } = props
  const name = getDisplayModelName(model)
  return (
    <>
      {props.heading ? <Heading {...props.heading} /> : null}
      <ComboboxItem
        index={props.index}
        value={modelPickerModelKey(model.instanceId, model.slug)}
        disabled={Boolean(props.disabledReason)}
        title={name}
        data-model-option={model.slug}
        className={cn(
          'min-h-11 w-full min-w-0! cursor-pointer gap-3 rounded-md px-2 text-base text-ink data-highlighted:bg-surface-hover data-disabled:opacity-40',
          props.isSelected &&
            'bg-surface-selected data-highlighted:bg-surface-active',
        )}
      >
        <ModelMark
          modelId={model.slug}
          modelLabel={model.name}
          providerId={model.maker ?? providerForModel(model.slug)}
          providerIconSvg={model.providerIcon}
          providerLabel={model.provider ?? model.entry.displayName}
        />
        <span className="max-w-full min-w-0 shrink-0 truncate">
          {name}
          <span className="sr-only">, {model.entry.displayName}</span>
        </span>
        {model.provider ? (
          <span
            data-model-provider
            className="flex shrink-0 items-center gap-1.5 text-ink-faint"
          >
            {model.provider}
            {model.paidBy ? <ConnectionIcon kind={model.paidBy} /> : null}
          </span>
        ) : null}
        {model.isUnavailable ? (
          <span className="shrink-0 text-warn">Unavailable</span>
        ) : null}
        {props.disabledReason && props.disabledReason !== props.reasonForAll ? (
          <span className="ml-auto min-w-0 truncate text-sm">
            {props.disabledReason}
          </span>
        ) : null}
        {props.isSelected ? (
          <Check aria-hidden className="ml-auto size-4 shrink-0" />
        ) : null}
      </ComboboxItem>
    </>
  )
}

function Columns({ picker }: { picker: Picker }) {
  const onAddProvider = picker.harnesses?.onAddProvider
  return (
    <>
      <div className="flex shrink-0 items-center gap-2 px-3 pb-2">
        <ComboboxPrimitive.Input
          {...picker.search}
          aria-label={picker.search.placeholder}
          data-slot="combobox-input"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          className="h-control-md min-w-0 flex-1 rounded-md bg-surface px-3 text-base text-ink outline-none placeholder:text-ink-faint focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50"
        />
        {onAddProvider ? (
          <Button
            type="button"
            variant="muted"
            onClick={onAddProvider}
            className="shrink-0"
          >
            <Plus aria-hidden />
            Add provider
          </Button>
        ) : null}
      </div>
      {picker.harnesses && picker.harnesses.instanceEntries.length > 1 ? (
        <Runners harnesses={picker.harnesses} />
      ) : null}
      <ModelPickerList
        {...picker.list}
        className="px-2 pb-2"
        renderItem={(key, index) => {
          const row = picker.rowOf(key)
          return row?.kind === 'model' ? (
            <ModelRow
              {...row}
              index={index}
              reasonForAll={picker.reasonForAll}
            />
          ) : (
            <Row row={row} index={index} isSearching={picker.isSearching} />
          )
        }}
      />
      <ModelPickerProviderNotices
        {...picker.notices}
        emptyLabel="No models found"
      />
      {picker.foot}
    </>
  )
}

/** iii's sheet: every model under its provider, the effort at the foot. */
export const phone: NonNullable<PickerLook['phone']> = {
  sheet: 'Model',
  list: {
    starred: null,
    short: Number.POSITIVE_INFINITY,
    first: 0,
    byProvider: true,
  },
  classes: {
    docked: 'min-h-64 w-full shrink-0 grow basis-64 flex-col',
    // The sheet has its height already.
    alone: 'max-h-none min-h-0! w-full flex-1 flex-col',
    body: 'h-auto w-full shrink-0 grow flex-col',
    effort: 'w-full shrink-0 bg-surface',
    effortList: 'px-3 py-3',
    note: 'px-3 py-2',
    notices: 'px-3 py-2',
  },
  Columns,
  LastLine,
  Manage: null,
}
