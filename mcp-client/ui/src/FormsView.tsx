import { Button, Checkbox, Input, SegmentedControl, Select, StatusPanel } from '@iii-dev/console-ui'
import { useId, useState } from 'react'
import type { Api } from './api'
import {
  type Answered,
  contentOf,
  type FormContent,
  type FormDraft,
  fieldHint,
  lostAnswer,
  missingFields,
  soleChoice,
  splitForms,
  unsafeFields,
} from './forms'
import { ResultView } from './ResultView'
import { requiredText } from './schema-form'
import type { FormAction, FormField, OpenForm } from './types'

const BOOLEAN = [
  { value: 'unset', label: 'Unset' },
  { value: 'true', label: 'True' },
  { value: 'false', label: 'False' },
]

function Field({
  field,
  value,
  onChange,
  disabled,
}: {
  field: FormField
  value: string | string[] | undefined
  onChange: (next: string | string[]) => void
  disabled: boolean
}) {
  const id = useId()
  const hint = fieldHint(field)
  const text = typeof value === 'string' ? value : ''
  const chosen = Array.isArray(value) ? value : []
  const grouped = field.kind === 'choices' || field.kind === 'boolean'
  const control =
    field.kind === 'choice' ? (
      <Select
        id={id}
        value={text || undefined}
        options={field.options}
        onChange={onChange}
        allowEmpty={!field.required}
        onClear={() => onChange('')}
        placeholder="Choose"
        disabled={disabled}
      />
    ) : field.kind === 'choices' ? (
      field.options.map((option) => (
        <Checkbox
          key={option.value}
          label={option.label}
          aria-label={`${field.label}: ${option.label}`}
          checked={chosen.includes(option.value)}
          onChange={(event) =>
            onChange(
              event.target.checked ? [...chosen, option.value] : chosen.filter((picked) => picked !== option.value),
            )
          }
        />
      ))
    ) : field.kind === 'boolean' ? (
      <SegmentedControl
        variant="radio"
        aria-label={field.label}
        value={text || 'unset'}
        options={BOOLEAN}
        onChange={(next) => onChange(next === 'unset' ? '' : next)}
      />
    ) : (
      <Input
        id={id}
        value={text}
        inputMode={field.kind === 'string' ? undefined : 'decimal'}
        autoComplete="off"
        onChange={onChange}
      />
    )
  return (
    <div className="mcp-ui-field">
      <label className="mcp-ui-field-label" htmlFor={grouped ? undefined : id}>
        {field.label}
        {field.required ? null : <code>optional</code>}
      </label>
      {field.description ? <p className="mcp-ui-quiet-line">{field.description}</p> : null}
      {control}
      {hint ? <p className="mcp-ui-quiet-line">{hint}</p> : null}
    </div>
  )
}

/** One form a server waits on. Its texts are the server's, drawn as plain text: a link or a picture in them would
 * reach out in the person's name. A form that is one choice is answered by its buttons, none of them the default. */
function FormCard({
  api,
  form,
  refused,
  onAnswer,
}: {
  api: Api
  form: OpenForm
  /** Why the last answer did nothing. */
  refused: string | null
  onAnswer: (answer: Answered) => void
}) {
  const [draft, setDraft] = useState<FormDraft>({})
  const [sending, setSending] = useState(false)
  const [invalid, setInvalid] = useState<string | null>(null)
  const sole = soleChoice(form)
  const error = invalid ?? (sending ? null : refused)

  const send = async (action: FormAction, content: FormContent = {}) => {
    if (sending) return
    setSending(true)
    setInvalid(null)
    const started = performance.now()
    const answered = await api.answerForm(form.id, action, content).catch(lostAnswer)
    const { id, server, tool } = form
    onAnswer({ id, server, tool, action, answered, ms: performance.now() - started })
    setSending(false)
  }
  const submit = () => {
    const missing = missingFields(form, draft)
    const unsafe = unsafeFields(form, draft)
    if (missing.length > 0) setInvalid(requiredText(missing))
    else if (unsafe.length > 0) setInvalid(`${unsafe.join(', ')}: too large a number to send exactly`)
    else void send('accept', contentOf(form, draft))
  }

  return (
    <section className="mcp-ui-card" aria-label={`Form of ${form.tool}`} aria-busy={sending}>
      <div className="mcp-ui-card-head">
        <h3 className="mcp-ui-card-title">
          <code>{form.tool}</code>
        </h3>
        <span className="mcp-ui-quiet-line">
          {form.server} · expires {new Date(form.expires_at).toLocaleString()}
        </span>
      </div>
      <fieldset className="mcp-ui-fields" disabled={sending}>
        {form.parts.map((part) => (
          <div key={part.key} className="mcp-ui-fields">
            <p className="mcp-ui-form-message">{part.message}</p>
            {sole ? (
              <>
                <p className="mcp-ui-field-label">{sole.field.label}</p>
                {sole.field.description ? <p className="mcp-ui-quiet-line">{sole.field.description}</p> : null}
              </>
            ) : (
              part.fields.map((field) => (
                <Field
                  key={field.name}
                  field={field}
                  value={draft[part.key]?.[field.name]}
                  disabled={sending}
                  onChange={(next) => {
                    setInvalid(null)
                    setDraft((d) => ({ ...d, [part.key]: { ...d[part.key], [field.name]: next } }))
                  }}
                />
              ))
            )}
          </div>
        ))}
        <div className="mcp-ui-run mcp-ui-form-actions">
          {sole ? (
            sole.field.options.map((option) => (
              <Button
                key={option.value}
                size="sm"
                variant="secondary"
                onClick={() => void send('accept', { [sole.part.key]: { [sole.field.name]: option.value } })}
              >
                {option.label}
              </Button>
            ))
          ) : (
            <Button size="sm" onClick={submit}>
              Send answer
            </Button>
          )}
          <Button size="sm" variant="ghost" onClick={() => void send('decline')}>
            Decline
          </Button>
        </div>
      </fieldset>
      {sending ? (
        <p className="mcp-ui-quiet-line" role="status">
          Sending…
        </p>
      ) : null}
      {error ? (
        <p className="mcp-ui-input-error" role="alert">
          {error}
        </p>
      ) : null}
    </section>
  )
}

function EndedCard({ ended }: { ended: Answered }) {
  const { answered, action, tool } = ended
  const detail = answered.message ?? undefined
  if (answered.outcome === 'unknown')
    return <StatusPanel variant="warn" role="alert" headline={`${tool}: outcome unknown`} detail={detail} />
  if (answered.outcome === 'not_sent')
    return <StatusPanel variant="alert" role="alert" headline={`${tool}: not sent`} detail={detail} />
  if (answered.outcome === 'failed' && action !== 'accept')
    return <StatusPanel variant="info" role="status" headline={`${tool}: declined`} detail={detail} />
  return (
    <section className="mcp-ui-card" aria-label={`Outcome of ${tool}`}>
      <h3 className="mcp-ui-card-title">
        <code>{tool}</code>
      </h3>
      <ResultView
        result={answered.result}
        error={answered.outcome === 'failed' ? (answered.message ?? 'The call failed') : null}
        ms={ended.ms}
        running={false}
      />
    </section>
  )
}

/** The forms of one server that wait for a person, and how those answered here ended. The page keeps the answers,
 * so an outcome that comes after the person moved on is still there. */
export function FormsView({
  api,
  server,
  forms,
  answers,
  onAnswer,
}: {
  api: Api
  server: string
  forms: OpenForm[]
  answers: Answered[]
  onAnswer: (answer: Answered) => void
}) {
  const { open, refused, ended } = splitForms(forms, answers, server)
  return (
    <div className="mcp-ui-detail mcp-ui-forms">
      {open.length === 0 && ended.length === 0 ? (
        <p className="mcp-ui-quiet-line">No form is waiting. Forms left open are lost when the worker restarts.</p>
      ) : null}
      {open.map((form) => (
        <FormCard
          key={form.id}
          api={api}
          form={form}
          refused={refused.get(form.id)?.answered.message ?? null}
          onAnswer={onAnswer}
        />
      ))}
      {ended.length > 0 ? (
        <p className="mcp-ui-quiet-line">Outcomes stay here until this page is closed or reloaded.</p>
      ) : null}
      {ended.map((end) => (
        <EndedCard key={end.id} ended={end} />
      ))}
    </div>
  )
}
