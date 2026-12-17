import { ChevronDown, SlidersHorizontal } from '@iii-workers/icons'
import { ComposerPill } from '@/components/ui/ComposerPill'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import type {
  AgentOption,
  AgentOptionChoice,
  AgentOptionsView,
} from '@/lib/backend/acp-options'
import type { AgentOptionsHandle } from './use-agent-options'

export interface AgentOptionsProps {
  options: AgentOptionsHandle
  /** A turn runs: a change reaches the agent with the next message. */
  running: boolean
  disabled?: boolean
}

export const RESET_LABEL = "Use the settings' default"

/** The option's values, plus its current one marked `gone` when the agent no longer offers it. */
export function choicesOf(
  option: AgentOption,
): Array<AgentOptionChoice & { gone?: true }> {
  const { value } = option
  if (typeof value !== 'string' || option.values.some((c) => c.value === value))
    return option.values
  return [
    ...option.values,
    {
      value,
      name: `${value} (no longer offered)`,
      description: null,
      gone: true,
    },
  ]
}

/** The mode's name, then each other permission option's that is not `default`. */
export function agentOptionsLabel(view: AgentOptionsView): string {
  const names = view.options
    .filter((option) => option.permission)
    .filter((option, i) => i === 0 || option.value !== 'default')
    .flatMap(
      (option) =>
        choicesOf(option).find((c) => c.value === option.value)?.name ?? [],
    )
  return names.length > 0 ? names.join(' · ') : 'Options'
}

/** What happens to the chat's permission requests, then when a change applies. */
export function agentOptionsNotes(
  view: AgentOptionsView,
  running: boolean,
): string[] {
  const requests =
    view.autoAllow && !view.asks
      ? 'acp-client allows every request in this chat. Pick a mode to be asked.'
      : 'This chat shows you each request.'
  return running
    ? ['Takes effect with your next message.', requests]
    : [requests]
}

function ChoiceText({
  name,
  description,
}: {
  name: string
  description: string | null
}) {
  return (
    <span className="flex min-w-0 flex-col">
      <span>{name}</span>
      {description ? (
        <span className="text-xs text-ink-faint">{description}</span>
      ) : null}
    </span>
  )
}

/** An ACP agent's mode and other options in the composer's toolbar. */
export function AgentOptionsMenu({
  options,
  running,
  disabled,
}: AgentOptionsProps) {
  const { view } = options
  const label = agentOptionsLabel(view)
  return (
    <DropdownMenu
      onOpenChange={(open) => {
        // The agent may have changed its mode since the last notice.
        if (open) options.refresh()
      }}
    >
      <DropdownMenuTrigger
        disabled={disabled}
        aria-label={`Agent mode: ${label}`}
        render={<ComposerPill className="max-w-56" />}
      >
        <SlidersHorizontal aria-hidden className="size-4 shrink-0" />
        <span className="composer-fold-label truncate">{label}</span>
        <ChevronDown aria-hidden className="size-4 shrink-0" strokeWidth={1} />
      </DropdownMenuTrigger>
      <DropdownMenuContent side="top" align="start" className="w-80">
        {options.error ? (
          <p role="alert" className="px-2 py-1 text-xs text-alert">
            {options.error}
          </p>
        ) : null}
        {view.options
          .filter((option) => option.type === 'select')
          .map((option) => (
            <DropdownMenuRadioGroup key={option.id} value={option.value}>
              <DropdownMenuLabel>{option.name}</DropdownMenuLabel>
              {choicesOf(option).map((choice) => (
                <DropdownMenuRadioItem
                  key={choice.value}
                  value={choice.value}
                  disabled={choice.gone}
                  // The row, not the group: the group stays still when the
                  // checked row is chosen, and that pick must count too.
                  onSelect={() => options.pick(option.id, choice.value)}
                >
                  <ChoiceText
                    name={choice.name}
                    description={choice.description}
                  />
                </DropdownMenuRadioItem>
              ))}
            </DropdownMenuRadioGroup>
          ))}
        {view.options
          .filter((option) => option.type === 'boolean')
          .map((option) => (
            <DropdownMenuCheckboxItem
              key={option.id}
              box
              checked={option.value === true}
              onCheckedChange={(checked) => options.pick(option.id, checked)}
            >
              <ChoiceText name={option.name} description={option.description} />
            </DropdownMenuCheckboxItem>
          ))}
        <DropdownMenuSeparator />
        {view.chosen ? (
          // Open, so a refused reset shows its alert here.
          <DropdownMenuItem closeOnClick={false} onSelect={options.reset}>
            {RESET_LABEL}
          </DropdownMenuItem>
        ) : null}
        {agentOptionsNotes(view, running).map((note) => (
          <p key={note} className="px-2 py-1 text-xs text-ink-faint">
            {note}
          </p>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
