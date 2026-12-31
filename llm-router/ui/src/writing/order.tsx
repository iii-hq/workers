import { Button, IconButton, type JsonValue, ModelPicker } from '@iii-dev/console-ui'
import { ArrowDown, ArrowUp, Trash2 } from '@iii-workers/icons'
import { useRef } from 'react'
import { type Draft, Fold } from './fields'
import { orderLabel } from './names'
import { at, errorAt, put } from './value'

/** The setting is the router's own, beside the block `writing`. */
export const ORDER = 'small_models'

export function ModelOrder({
  standard,
  linked,
  ...draft
}: Draft & { standard: JsonValue | undefined; linked?: string }) {
  const { value, onChange, live } = draft
  const saved = at(value, [ORDER])
  const usual = Array.isArray(standard) ? standard : []
  const order = Array.isArray(saved) ? saved : usual
  const isUsual = (entries: JsonValue[]) => JSON.stringify(entries) === JSON.stringify(usual)
  const save = (next: JsonValue[]) => onChange(put(value, [ORDER], isUsual(next) ? undefined : next))
  const move = (from: number, to: number) => {
    const next = [...order]
    next.splice(to, 0, ...next.splice(from, 1))
    save(next)
  }
  const box = useRef<HTMLDivElement>(null)
  /** The pressed button goes with its model, so the next one takes the focus. */
  const remove = (index: number) => {
    save(order.filter((_, other) => other !== index))
    requestAnimationFrame(() => {
      const rows = box.current?.querySelectorAll('li') ?? []
      const next = rows[Math.min(index, rows.length - 1)] ?? box.current?.querySelector('.llmr-txt-order-actions')
      ;[...(next?.querySelectorAll('button') ?? [])].at(rows.length > 0 ? -1 : 0)?.focus()
    })
  }
  const error = errorAt(draft.errors, [ORDER])
  return (
    <Fold
      title="Small models"
      note="Which ones are tried, and in what order"
      wrong={error !== undefined}
      link={{ field: ORDER, asked: linked === ORDER }}
    >
      {() => (
        <div ref={box} className="llmr-txt-nested">
          <p className="llmr-txt-quiet">
            The first one you have writes when the model is on Automatic, and answers every worker that asks for a small
            model. For a text, the next one takes over when a model fails. A provider that isn't in this list never gets
            a text, unless you choose its model.
          </p>
          <ol className="llmr-txt-order">
            {order.map((entry, index) => {
              const name = orderLabel(String(entry), live.models.list)
              return (
                <li key={String(entry)}>
                  <span>{name}</span>
                  <IconButton
                    label={`Move ${name} up`}
                    size="sm"
                    variant="ghost"
                    disabled={index === 0}
                    onClick={() => move(index, index - 1)}
                  >
                    <ArrowUp size={16} aria-hidden />
                  </IconButton>
                  <IconButton
                    label={`Move ${name} down`}
                    size="sm"
                    variant="ghost"
                    disabled={index === order.length - 1}
                    onClick={() => move(index, index + 1)}
                  >
                    <ArrowDown size={16} aria-hidden />
                  </IconButton>
                  <IconButton label={`Remove ${name}`} size="sm" variant="ghost" onClick={() => remove(index)}>
                    <Trash2 size={16} aria-hidden />
                  </IconButton>
                </li>
              )
            })}
          </ol>
          {error ? <p role="alert">{error}</p> : null}
          <div className="llmr-txt-order-actions">
            <ModelPicker
              value={null}
              options={live.models.list.filter((model) => !order.includes(model.id))}
              loading={live.loading}
              placeholder="Add a model"
              showProviderConfiguration={false}
              showReasoningEffort={false}
              thinkingLevel="default"
              onThinkingLevelChange={() => {}}
              onChange={(model) => save([...order, model])}
            />
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={isUsual(order)}
              onClick={() => onChange(put(value, [ORDER], undefined))}
            >
              Back to the standard order
            </Button>
          </div>
        </div>
      )}
    </Fold>
  )
}
