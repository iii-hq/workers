import { Switch } from '@/components/shadcn/switch'
import {
  SheetMenuGroup,
  SheetMenuRow,
  SheetOptionList,
} from '@/components/ui/SheetNavigation'
import {
  type AgentOptionsProps,
  agentOptionsNotes,
  choicesOf,
  RESET_LABEL,
} from './AgentOptionsMenu'

/** The menu's content as a page of the phone's chat settings sheet. */
export function AgentOptionsPanel({
  options,
  running,
  permissionMode,
  disabled,
}: AgentOptionsProps) {
  const { view } = options
  const switches = view.options.filter((option) => option.type === 'boolean')
  return (
    <div className="space-y-5 px-4 pb-4">
      {options.error ? (
        <p role="alert" className="px-1 text-sm text-alert">
          {options.error}
        </p>
      ) : null}
      {view.options
        .filter((option) => option.type === 'select')
        .map((option) => {
          const pick = (value: string) => options.pick(option.id, value)
          return (
            <fieldset key={option.id} className="min-w-0">
              <legend className="mb-2 px-1 font-sans text-meta font-medium text-ink-ghost">
                {option.name}
              </legend>
              <SheetOptionList
                value={typeof option.value === 'string' ? option.value : ''}
                disabled={disabled}
                onChange={pick}
                onReselect={pick}
                options={choicesOf(option).map((choice) => ({
                  value: choice.value,
                  label: choice.name,
                  description: choice.description ?? undefined,
                  disabled: choice.gone,
                }))}
              />
            </fieldset>
          )
        })}
      {switches.length > 0 ? (
        <SheetMenuGroup>
          {switches.map((option) => (
            <div
              key={option.id}
              className="flex min-h-14 items-center gap-3 px-3 py-2 font-sans text-base text-ink"
            >
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="font-medium">{option.name}</span>
                {option.description ? (
                  <span className="leading-relaxed text-ink-faint">
                    {option.description}
                  </span>
                ) : null}
              </span>
              <Switch
                aria-label={option.name}
                checked={option.value === true}
                disabled={disabled}
                onCheckedChange={(checked) => options.pick(option.id, checked)}
              />
            </div>
          ))}
        </SheetMenuGroup>
      ) : null}
      {view.chosen ? (
        <SheetMenuGroup>
          <SheetMenuRow
            label={RESET_LABEL}
            showChevron={false}
            disabled={disabled}
            onClick={options.reset}
          />
        </SheetMenuGroup>
      ) : null}
      <div className="space-y-1 px-1 text-sm text-ink-faint">
        {agentOptionsNotes(view, running, permissionMode).map((note) => (
          <p key={note}>{note}</p>
        ))}
      </div>
    </div>
  )
}
