import { type Host, Selector, Switch } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useId, useState } from 'react'
import { Field, TextArea } from '../components'
import { asRecord } from './choices'
import type { Draft } from './draft'

type Check = NonNullable<Draft['onlyIf']>
type Choice = Pick<Check, 'functionId' | 'namespace'>
const emptyCheck: Check = { functionId: '', namespace: '', input: '' }
const keyOf = ({ functionId, namespace }: Choice) => JSON.stringify([functionId, namespace])

/** The same function can be registered in more than one namespace. */
function functions(answer: unknown): Choice[] {
  const rows = asRecord(answer)?.functions
  if (!Array.isArray(rows)) return []
  const found = new Map<string, Choice>()
  for (const item of rows) {
    const row = asRecord(item)
    if (typeof row?.function_id !== 'string' || !row.function_id) continue
    if (/(?:^|::)cron::schedules::(?:create|update|resume|run)$/.test(row.function_id)) continue
    if (/(?:^|::)harness::schedules::start_fresh$/.test(row.function_id)) continue
    const choice = { functionId: row.function_id, namespace: typeof row.namespace === 'string' ? row.namespace : '' }
    found.set(keyOf(choice), choice)
  }
  return [...found.values()].sort((a, b) => a.functionId.localeCompare(b.functionId))
}

export function OnlyIf({
  host,
  value,
  onChange,
}: {
  host: Host
  value: Draft['onlyIf']
  onChange: (check: Draft['onlyIf']) => void
}) {
  const id = useId()
  const [options, setOptions] = useState<Choice[]>()
  const [error, setError] = useState<string>()
  const enabled = !!value
  useEffect(() => {
    if (!enabled) return
    let current = true
    setError(undefined)
    host.iii.call('engine::functions::list', {}).then(
      (answer) => current && setOptions(functions(answer)),
      (error) => current && setError(errorMessage(error)),
    )
    return () => {
      current = false
    }
  }, [host, enabled])
  const choices = [...(options ?? [])]
  if (value?.functionId && !choices.some((option) => keyOf(option) === keyOf(value))) choices.unshift(value)
  return (
    <>
      <Field label="Only if" htmlFor={id} hint="Check before starting the agent. Run now skips the check.">
        <Switch
          id={id}
          aria-label="Only if"
          checked={enabled}
          onChange={(event) => onChange(event.target.checked ? emptyCheck : undefined)}
        />
      </Field>
      {value ? (
        <>
          <Field
            label="Check function"
            htmlFor={`${id}-function`}
            hint={
              error ??
              'It answers true or false, or {"decision": "skip", "reason": "…"}. If the answer is neither yes nor no, the run fails. Run now skips the check.'
            }
          >
            <Selector
              id={`${id}-function`}
              aria-label="Check function"
              placeholder="Choose a function"
              loading={!options && !error}
              value={value.functionId ? keyOf(value) : undefined}
              options={choices.map((choice) => ({
                value: keyOf(choice),
                label: choice.functionId,
                description: choice.namespace || undefined,
              }))}
              onChange={(key) => {
                const selected = choices.find((choice) => keyOf(choice) === key)
                if (selected && key !== keyOf(value)) onChange({ ...selected, input: '' })
              }}
            />
          </Field>
          <Field label="Input (optional JSON)" htmlFor={`${id}-input`}>
            <TextArea
              id={`${id}-input`}
              value={value.input}
              placeholder="{}"
              onChange={(input) => onChange({ ...value, input })}
            />
          </Field>
        </>
      ) : null}
    </>
  )
}
