import { Button, SettingsField, ShadcnTextarea } from '@iii-dev/console-ui'
import { useRef, useState } from 'react'
import { type Draft, TextField, Variables, withoutName } from './fields'
import { at, errorAt, type Path, put } from './value'
import { keepAsText } from './variables'

interface Row {
  id: number
  text: string
}

const rowsOf = (texts: string[]): Row[] => texts.map((text, id) => ({ id, text }))

/** Keep blank rows on screen, including the newline just typed after a word. */
function useList({ value, onChange }: Draft, path: Path) {
  const saved = at(value, path)
  const texts = Array.isArray(saved) ? saved.filter((text): text is string => typeof text === 'string') : []
  const matches = (list: string[]) => list.length === texts.length && list.every((text, i) => text === texts[i])
  const [edit, setEdit] = useState<{ rows: Row[]; saved: string[] }>()
  // The host can replace the entry, for example when the person discards an edit.
  if (edit && !matches(edit.saved)) setEdit(undefined)
  const rows = edit?.rows ?? rowsOf(texts)
  const change = (next: Row[]) => {
    const kept = next.map(({ text }) => text.trim()).filter(Boolean)
    setEdit({ rows: next, saved: kept })
    if (matches(kept) && (kept.length > 0 || saved === undefined)) return
    onChange(put(value, path, kept.length > 0 ? kept : undefined))
  }
  return { rows, change }
}

/** Only drafts use these, wherever the person can set a style. */
export function StyleLists({ base, ...draft }: Draft & { base: Path }) {
  const examples = [...base, 'examples']
  const never = [...base, 'never']
  const { rows, change } = useList(draft, examples)
  const words = useList(draft, never)
  const box = useRef<HTMLDivElement>(null)
  const focus = (index: number) => {
    requestAnimationFrame(() => {
      const fields = box.current?.querySelectorAll('textarea')
      const next = fields?.[index] ?? fields?.[index - 1] ?? box.current?.querySelector('button')
      next?.focus()
    })
  }
  const here = base.length > 0
  return (
    <>
      <SettingsField
        label="Examples"
        field={examples.join('.')}
        description={`Add up to 20 texts you wrote, each up to 1,500 characters. They go to the model provider for each draft so it can follow your tone and length.${here ? ' They replace your usual examples here.' : ''}`}
        error={errorAt(draft.errors, examples)}
        layout="stacked"
        controlSize="full"
        renderControl={(props) => (
          // The field's label would name one button, and press it: the group has it instead.
          // biome-ignore lint/a11y/useSemanticElements: a fieldset would add a frame.
          <div
            {...withoutName(props)}
            ref={box}
            role="group"
            aria-label="Examples"
            tabIndex={-1}
            className="llmr-txt-text"
          >
            {rows.map(({ id, text }, index) => {
              const update = (next: string) => change(rows.map((row) => (row.id === id ? { id, text: next } : row)))
              return (
                <div className="llmr-txt-text" key={id}>
                  <ShadcnTextarea
                    id={`${props.id}.${index}`}
                    aria-label={`Example ${index + 1}`}
                    rows={3}
                    value={text}
                    onChange={({ target }) => update(target.value)}
                  />
                  <Variables text={text} onKeep={() => update(keepAsText(text))} />
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    className="llmr-txt-start"
                    aria-label={`Remove example ${index + 1}`}
                    onClick={() => {
                      change(rows.filter((row) => row.id !== id))
                      focus(index)
                    }}
                  >
                    Remove
                  </Button>
                </div>
              )
            })}
            <Button
              type="button"
              variant="secondary"
              className="llmr-txt-start"
              disabled={rows.length >= 20}
              onClick={() => {
                // One empty field is enough. More would stay on screen after a reset.
                const empty = rows.findIndex(({ text }) => text.trim() === '')
                if (empty < 0) change([...rows, { id: (rows.at(-1)?.id ?? -1) + 1, text: '' }])
                focus(empty < 0 ? rows.length : empty)
              }}
            >
              Add example
            </Button>
          </div>
        )}
      />
      <TextField
        {...draft}
        label="Words you never write"
        path={never}
        description={`One word or phrase per line, up to 100 lines of 80 characters each.${here ? ' These add to your usual list.' : ''}`}
        text={words.rows.map(({ text }) => text).join('\n')}
        onText={(next) => words.change(rowsOf(next.split('\n')))}
      />
    </>
  )
}
