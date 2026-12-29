import { useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectValue,
} from '@/components/shadcn/select'
import { FormSelectTrigger } from '@/components/ui/FormDialog'
import {
  choiceOf,
  KIND_WORDS,
  ONLY_HERE_HINT,
  projectToolsText,
  switchOf,
  TOOLS_TITLE,
  type ToolChoice,
  type ToolDraft,
  type ToolKind,
  type ToolRow,
  type ToolSwitches,
  toolChoiceLabel,
} from '@/lib/tool-switches'
import { ToolSwitchList } from './ToolSwitchList'

/** Stable, so React calls it once: when the button appears. */
const focusOnMount = (button: HTMLButtonElement | null) => button?.focus()

/**
 * The project dialog's "Skills and servers": how many have their own switch
 * here, and behind "Show" the settings' table with a choice per row. The dialog
 * keeps the draft and sends the chosen names with
 * `harness::projects::create|update`; "Only in this project" also switches the
 * name off in the Chat settings.
 */
export function ProjectToolsSection({
  kinds,
  stored,
  draft,
  onChoose,
  general,
  generalFailed,
  onRetryGeneral,
  error,
  stillOn,
  saving,
}: {
  kinds: readonly ToolKind[]
  /** The project's own switches, as saved. */
  stored: ToolSwitches
  draft: ToolDraft
  onChoose: (row: ToolRow, choice: ToolChoice) => void
  /** The general switches; undefined while the settings aren't read. */
  general: ToolSwitches | undefined
  /** They could not be read; `onRetryGeneral` reads them again. */
  generalFailed: boolean
  onRetryGeneral: () => void
  error?: string
  /** The project is saved, but a name is still on everywhere. */
  stillOn?: string
  saving: boolean
}) {
  const ids = useId()
  const [shown, setShown] = useState(false)
  const onInGeneral = (row: ToolRow) =>
    general && switchOf(general, row.kind, row.name) !== false
  return (
    <fieldset data-project-tools="" className="flex min-w-0 flex-col gap-2">
      <legend className="mb-2 text-sm font-medium text-ink">
        {TOOLS_TITLE}
      </legend>
      <div className="flex items-center gap-3">
        <p className="min-w-0 flex-1 text-sm text-ink-faint">
          {projectToolsText(stored, draft)}
        </p>
        <Button
          type="button"
          variant="outline"
          aria-label={`${shown ? 'Hide' : 'Show'} skills and servers`}
          aria-expanded={shown}
          aria-controls={shown ? `${ids}-table` : undefined}
          onClick={() => setShown(!shown)}
        >
          {shown ? 'Hide' : 'Show'}
        </Button>
      </div>
      {stillOn ? (
        <div className="flex flex-wrap items-center gap-2">
          <p
            role="alert"
            className="min-w-0 flex-1 basis-48 text-xs text-alert"
          >
            {stillOn}
          </p>
          <Button
            ref={focusOnMount}
            type="submit"
            size="sm"
            variant="outline"
            disabled={saving}
          >
            Try again
          </Button>
        </div>
      ) : null}
      {error ? (
        <p role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
      {shown ? (
        <div id={`${ids}-table`} className="flex min-w-0 flex-col gap-2">
          {general ? null : (
            <div className="flex flex-wrap items-center gap-2 text-xs text-ink-faint">
              <p role="status">
                {generalFailed
                  ? 'The settings for every project could not be read, so “Only in this project” is missing.'
                  : 'Reading the settings for every project…'}
              </p>
              {generalFailed ? (
                <Button
                  type="button"
                  size="xs"
                  variant="outline"
                  onClick={onRetryGeneral}
                >
                  Try again
                </Button>
              ) : null}
            </div>
          )}
          <ToolSwitchList
            inForm
            kinds={kinds}
            switched={stored}
            hint={(row) =>
              choiceOf(row, stored, draft) === 'only'
                ? ONLY_HERE_HINT
                : undefined
            }
            control={(row) => (
              <ChoiceSelect
                row={row}
                choice={choiceOf(row, stored, draft)}
                general={onInGeneral(row)}
                disabled={saving}
                onChoose={(choice) => onChoose(row, choice)}
              />
            )}
          />
        </div>
      ) : null}
    </fieldset>
  )
}

function ChoiceSelect({
  row,
  choice,
  general,
  disabled,
  onChoose,
}: {
  row: ToolRow
  choice: ToolChoice
  /** On in general; undefined while that isn't read. */
  general: boolean | undefined
  disabled: boolean
  onChoose: (choice: ToolChoice) => void
}) {
  const choices: ToolChoice[] = ['inherit', 'on', 'off']
  // Off in general already: "On here" is the same thing.
  if (choice === 'only' || (general && row.installed)) choices.push('only')
  const items = row.turnedOff
    ? [{ value: choice, label: 'Off in all of iii' }]
    : choices.map((value) => ({
        value,
        label: toolChoiceLabel(value, general),
      }))
  return (
    <Select
      value={choice}
      onValueChange={(value) => onChoose(value as ToolChoice)}
      items={items}
      disabled={disabled || row.turnedOff}
    >
      <FormSelectTrigger
        aria-label={`${row.name}, ${KIND_WORDS[row.kind]}: in this project`}
        className="h-9 w-48"
      >
        <SelectValue />
      </FormSelectTrigger>
      <SelectContent align="end">
        {items.map((item) => (
          <SelectItem key={item.value} value={item.value}>
            {item.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}
