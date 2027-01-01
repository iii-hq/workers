import {
  Badge,
  Button,
  CollapsibleCard,
  CollapsibleCardContent,
  CollapsibleCardTrigger,
  type JsonValue,
  ModelPicker,
  Select,
  SettingsField,
  ShadcnTextarea,
} from '@iii-dev/console-ui'
import { ChevronDown, ChevronRight } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import type { Live } from './live'
import { errorAt, type JsonObject, type Path, put, putText, textAt } from './value'
import { keepAsText, variablesIn } from './variables'

/** What every part of the page works on. */
export interface Draft {
  value: JsonValue
  onChange(next: JsonObject): void
  errors?: ReadonlyMap<string, string>
  live: Live
}

/** The thinking levels of `writing.thinking`. */
const LEVELS = [
  { value: 'default', label: 'The model decides' },
  { value: 'minimal', label: 'Very little' },
  { value: 'low', label: 'Little' },
  { value: 'medium', label: 'Medium' },
  { value: 'high', label: 'A lot' },
  { value: 'xhigh', label: 'Very much' },
]

/** The model and the thinking level of the settings at `base`. */
export function ModelFields({
  base,
  description,
  asked,
  empty,
  ...draft
}: Draft & {
  base: Path
  description?: string
  /** The model that a saved name stands for now, as the router says. */
  asked?: string | null
  /** What counts while nothing is chosen. A `level` is shown as chosen, a label as a choice. */
  empty: { model: string; thinking: { level: string } | { label: string } }
}) {
  const { value, onChange, errors, live } = draft
  const model = [...base, 'model']
  const thinking = [...base, 'thinking']
  const chosen = textAt(value, thinking) || ('level' in empty.thinking ? empty.thinking.level : '')
  const other = 'label' in empty.thinking ? empty.thinking.label : undefined
  // A level this page doesn't know stays visible.
  const levels =
    LEVELS.some((level) => level.value === chosen) || !chosen ? LEVELS : [...LEVELS, { value: chosen, label: chosen }]
  return (
    <>
      <SettingsField
        label="Model"
        field={model.join('.')}
        description={description}
        error={errorAt(errors, model)}
        renderControl={(props) => (
          // biome-ignore lint/a11y/useSemanticElements: the picker has no label of its own; a fieldset would add a frame.
          <div {...withoutName(props)} role="group" aria-label="Model" tabIndex={-1} className="llmr-txt-picker">
            <ModelPicker
              value={modelShown(textAt(value, model).trim(), asked, live.models.list)}
              options={live.models.list}
              loading={live.loading}
              // Its editor saves this whole entry, and what is typed here would be gone.
              showProviderConfiguration={false}
              // Texts have levels of their own, in the next field.
              showReasoningEffort={false}
              thinkingLevel="default"
              onThinkingLevelChange={() => {}}
              onChange={(next) => onChange(put(value, model, next))}
              automatic={{ label: empty.model, onSelect: () => onChange(put(value, model, undefined)) }}
            />
          </div>
        )}
      />
      <SettingsField
        label="Thinking"
        field={thinking.join('.')}
        description={base.length === 0 ? 'More thinking takes longer and can cost more.' : undefined}
        error={errorAt(errors, thinking)}
        renderControl={(props) => (
          <Select
            {...props}
            value={chosen || undefined}
            options={levels}
            // What counts anyway isn't saved.
            onChange={(next) =>
              onChange(
                put(value, thinking, 'level' in empty.thinking && next === empty.thinking.level ? undefined : next),
              )
            }
            placeholder={other}
            allowEmpty={other !== undefined}
            emptyLabel={other}
            onClear={() => onChange(put(value, thinking, undefined))}
          />
        )}
      />
    </>
  )
}

/** A name such as `gpt-6-luna` is a choice too, so the model it stands for is shown. The name stays saved. */
function modelShown(saved: string, asked: string | null | undefined, models: readonly { id: string }[]): string | null {
  const isListed = (id: string) => models.some((model) => model.id === id)
  if (saved && !isListed(saved) && asked && isListed(asked)) return asked
  return saved || null
}

/** A `div` takes no `name`. */
export function withoutName<T extends { name?: string }>({ name: _, ...props }: T) {
  return props
}

/** A field for a longer text, with what counts while it is empty below it. */
export function TextField({
  label,
  path,
  description,
  placeholder,
  whenEmpty,
  always,
  text,
  onText,
  ...draft
}: Draft & {
  label: string
  path: Path
  description?: string
  placeholder?: string
  whenEmpty?: string
  /** What counts beside it, empty or not. */
  always?: string
  /** For a field that is more than the key at `path`. */
  text?: string
  onText?(next: string): void
}) {
  const shown = text ?? textAt(draft.value, path)
  const change = (next: string) => (onText ? onText(next) : draft.onChange(putText(draft.value, path, next)))
  return (
    <SettingsField
      label={label}
      field={path.join('.')}
      description={description}
      error={errorAt(draft.errors, path)}
      layout="stacked"
      controlSize="full"
      renderControl={(props) => (
        <div className="llmr-txt-text">
          <ShadcnTextarea
            {...props}
            rows={2}
            placeholder={placeholder}
            value={shown}
            onChange={({ target }) => change(target.value)}
          />
          {whenEmpty && !shown.trim() ? <InUse label="Used while this is empty:" text={whenEmpty} /> : null}
          {always ? <InUse label="Built in, always used:" text={always} /> : null}
          <Variables text={shown} onKeep={() => change(keepAsText(shown))} />
        </div>
      )}
    />
  )
}

/** A `${NAME}` looks like text here, and can stop the router from reading any of its settings. */
export function Variables({ text, onKeep }: { text: string; onKeep(): void }) {
  const names = variablesIn(text)
  if (names.length === 0) return null
  const written = names.map((name) => `\${${name}}`).join(', ')
  return (
    <div className="llmr-txt-variables" role="status">
      <p>
        {names.length === 1
          ? `${written} stands for an environment variable.`
          : `${written} stand for environment variables.`}{' '}
        Without {names.length === 1 ? 'it' : 'them'} on this computer, the router can't read its settings.
      </p>
      <Button type="button" variant="ghost" size="sm" onClick={onKeep}>
        Keep it as text
      </Button>
    </div>
  )
}

function InUse({ label, text }: { label: string; text: string }) {
  return (
    <div className="llmr-txt-in-use">
      <span>{label}</span>
      <p>{text}</p>
    </div>
  )
}

/** A folded part. What is in it is built when it is opened for the first time. */
export function Fold({
  title,
  note,
  changed,
  wrong,
  link,
  startOpen = false,
  children,
}: {
  title: string
  note?: string
  /** It holds settings of the person. */
  changed?: boolean
  /** A field in it needs a look before anything can be saved. */
  wrong?: boolean
  /** The field a link into the settings can ask for, and whether it does. */
  link?: { field: string; asked: boolean }
  startOpen?: boolean
  children(): ReactNode
}) {
  const [open, setOpen] = useState(startOpen)
  const [built, setBuilt] = useState(startOpen)
  const asked = link?.asked ?? false
  const toggle = (next: boolean) => {
    setOpen(next)
    if (next) setBuilt(true)
  }
  useEffect(() => {
    if (!asked) return
    setOpen(true)
    setBuilt(true)
  }, [asked])
  const Chevron = open ? ChevronDown : ChevronRight
  return (
    <CollapsibleCard open={open} onOpenChange={toggle}>
      <CollapsibleCardTrigger className="llmr-txt-fold" data-field={link?.field}>
        <Chevron size={16} aria-hidden />
        <span className="llmr-txt-fold-copy">
          <span className="llmr-txt-fold-title">{title}</span>
          {note ? <span className="llmr-txt-fold-note">{note}</span> : null}
        </span>
        {wrong ? <Badge variant="alert">Check this</Badge> : changed ? <Badge>Changed</Badge> : null}
      </CollapsibleCardTrigger>
      <CollapsibleCardContent>{built ? children() : null}</CollapsibleCardContent>
    </CollapsibleCard>
  )
}
