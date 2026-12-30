import { ChevronDown, SlidersHorizontal } from '@iii-workers/icons'
import { useId, useState } from 'react'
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
import {
  type AgentOption,
  type AgentOptionChoice,
  type AgentOptionsView,
  requestsRule,
} from '@/lib/backend/acp-options'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import type { AgentOptionsHandle } from './use-agent-options'

export interface AgentOptionsProps {
  options: AgentOptionsHandle
  /** A turn runs: a change reaches the agent with the next message. */
  running: boolean
  /** The chat's permission mode; null while it has none (no approval gate) or it is not read yet. */
  permissionMode: PermissionMode | null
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

/** What happens to the chat's permission requests. */
function requestsNote(
  view: AgentOptionsView,
  permissionMode: PermissionMode | null,
): string {
  const hasMode = view.options.some((option) => option.permission)
  switch (requestsRule(view)) {
    case 'Shows requests':
      return 'This chat shows you each request.'
    case 'Allows edits':
      return `acp-client allows reads and file changes in this chat's folder, and shows you the rest.${hasMode ? ' Pick a mode to be asked for everything.' : ''}`
    case 'Allows all':
      return `acp-client allows every approval in this chat.${hasMode ? ' Pick a mode to be asked.' : ''}`
    case null:
      if (permissionMode === null) return 'This chat shows you each request.'
      return permissionMode === 'full'
        ? 'This chat is on Full, so every approval is allowed. Switch to Manual to be asked.'
        : 'This chat shows you each request. On Full, every approval is allowed.'
  }
}

/** When a change applies, then what happens to the chat's permission requests (the last line). */
export function agentOptionsNotes(
  view: AgentOptionsView,
  running: boolean,
  permissionMode: PermissionMode | null,
): string[] {
  const notes = [requestsNote(view, permissionMode)]
  // Also beside a picked option such as Plan, which shows every request.
  if (permissionMode !== null && view.rulesFollow)
    notes.unshift(
      'On Manual and Auto, this agent asks before it changes a file or runs a command.',
    )
  else if (permissionMode !== null && view.modeFollows)
    notes.unshift('The permission mode sets this mode too, until you pick one.')
  else if (permissionMode !== null && requestsRule(view) === null)
    notes.unshift('What this agent asks about is up to its own mode.')
  if (running) notes.unshift('Takes effect with your next message.')
  return notes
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
  permissionMode,
  disabled,
}: AgentOptionsProps) {
  const { view, error } = options
  const label = agentOptionsLabel(view)
  const rule = requestsRule(view)
  const notes = agentOptionsNotes(view, running, permissionMode)
  const ids = useId()
  const [open, setOpen] = useState(false)
  return (
    <DropdownMenu
      onOpenChange={(next) => {
        setOpen(next)
        // The agent may have changed its mode since the last notice.
        if (next) options.refresh()
      }}
    >
      <DropdownMenuTrigger
        disabled={disabled}
        aria-label={`Agent mode: ${label}${rule ? `, ${rule}` : ''}${error ? ' (your change was not made)' : ''}`}
        aria-describedby={`${ids}-requests`}
        render={
          <ComposerPill
            className="max-w-72"
            tone={error ? 'alert' : undefined}
          />
        }
      >
        <SlidersHorizontal aria-hidden className="size-4 shrink-0" />
        <span className="composer-fold-label truncate">{label}</span>
        {/* Never folds: it stands in for the permission mode. */}
        {rule ? <span className="shrink-0">{rule}</span> : null}
        <ChevronDown aria-hidden className="size-4 shrink-0" strokeWidth={1} />
      </DropdownMenuTrigger>
      <DropdownMenuContent
        side="top"
        align="start"
        className="w-80"
        aria-describedby={`${ids}-notes`}
      >
        {error ? (
          <p role="alert" className="px-2 py-1 text-xs text-alert">
            {error}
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
        {view.options.length > 0 ? <DropdownMenuSeparator /> : null}
        {view.chosen ? (
          <DropdownMenuItem onSelect={options.reset}>
            {RESET_LABEL}
          </DropdownMenuItem>
        ) : null}
        <div id={`${ids}-notes`}>
          {notes.map((note) => (
            <p key={note} className="px-2 py-1 text-xs text-ink-faint">
              {note}
            </p>
          ))}
        </div>
      </DropdownMenuContent>
      <span id={`${ids}-requests`} className="sr-only">
        {notes.at(-1)}
      </span>
      {/* Open, the menu's own alert says it. */}
      {error && !open ? (
        <span role="alert" className="sr-only">
          {error}
        </span>
      ) : null}
    </DropdownMenu>
  )
}
