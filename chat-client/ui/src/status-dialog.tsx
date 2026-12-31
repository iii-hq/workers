import { Button, Input, Select } from '@iii-dev/console-ui'
import { useState } from 'react'
import type { PersonStatus } from './api'
import { Glyph } from './custom'
import { EmojiPicker } from './emoji-picker'
import { Field, Foot, FormDialog, useSubmit } from './form'
import { Smile } from './icons'
import { chosenFor } from './later'
import { SERVER_SEES } from './people'
import { useScreen } from './screen'
import { PickTime, useChoices } from './when'

const NEVER = "Don't clear"
const PICK = 'Pick a time…'
/** What they write is as short as others see it. */
const MOST = 100

const SUGGESTIONS = [
  { emoji: '📅', text: 'In a meeting', after: '1 hour' },
  { emoji: '🚌', text: 'Commuting', after: '30 minutes' },
  { emoji: '🤒', text: 'Sick', after: 'Today' },
  { emoji: '🌴', text: 'On holiday', after: NEVER },
  { emoji: '🏠', text: 'Working remotely', after: 'Today' },
]

export function SetStatus({
  status,
  until,
  onClose,
}: {
  status: PersonStatus | null
  /** When the one that is there goes away, in words. */
  until: string | null
  onClose: () => void
}) {
  const { model } = useScreen()
  const choices = useChoices('status')?.choices
  const [emoji, setEmoji] = useState(status?.emoji ?? '')
  const [text, setText] = useState(status?.text ?? '')
  const [picked, setPicked] = useState<{ label: string; at: number } | null>(null)
  const [chosen, setAfter] = useState<string | null>(null)
  // What was chosen before stands there as it was chosen: "This week", not a date.
  const before = chosenFor(status?.until, choices)
  /** Another moment than the usual ones: one that was picked, or the one that is there. */
  const other = picked ?? (status?.until && !before ? { label: `Until ${until ?? 'then'}`, at: status.until } : null)
  const after = chosen ?? before ?? other?.label ?? (status ? NEVER : 'Today')
  const [picking, setPicking] = useState(false)
  const { busy, error, submit } = useSubmit(onClose)
  const set = (status: { emoji: string; text: string; until?: number }) => model.call('person::set-status', status)

  if (picking) {
    return (
      <PickTime
        busyButton="Choose"
        button="Choose"
        from={other?.at ?? status?.until}
        onChoose={async (moment) => {
          const label = moment.words.charAt(0).toUpperCase() + moment.words.slice(1)
          setPicked({ label, at: moment.at })
          setAfter(label)
        }}
        onClose={() => setPicking(false)}
        purpose="status"
        says={(words) => `Your status goes away ${words}.`}
        title="Clear after"
      />
    )
  }
  const options = [
    ...(other ? [other.label] : []),
    ...(choices?.map((c) => c.label) ?? [after].filter((label) => label !== other?.label)),
    PICK,
  ]
  const ends = after === other?.label ? other.at : choices?.find((c) => c.label === after)?.moment?.at
  return (
    <FormDialog
      onClose={onClose}
      onSubmit={submit(() => set({ emoji, text: text.trim(), ...(ends ? { until: ends } : {}) }))}
      title="Set a status"
    >
      <div className="tc-status">
        <EmojiPicker
          align="start"
          onPick={setEmoji}
          trigger={
            <button aria-label={emoji ? `Emoji: ${emoji}` : 'Emoji'} className="tc-status__emoji" type="button">
              {emoji ? <Glyph emoji={emoji} /> : <Smile size={16} />}
            </button>
          }
        />
        <Input
          aria-label="Status"
          autoFocus
          maxLength={MOST}
          onChange={setText}
          placeholder="What are you doing?"
          value={text}
        />
      </div>
      <ul aria-label="Suggestions" className="tc-suggest">
        {SUGGESTIONS.map((s) => (
          <li key={s.text}>
            <button
              className="tc-choice"
              onClick={() => {
                setEmoji(s.emoji)
                setText(s.text)
                setAfter(s.after)
              }}
              type="button"
            >
              <span aria-hidden className="tc-choice__glyph">
                {s.emoji}
              </span>
              <span className="tc-choice__label">{s.text}</span>
              <span className="tc-choice__hint">{s.after}</span>
            </button>
          </li>
        ))}
      </ul>
      <Field label="Clear after">
        {(id) => (
          <Select
            id={id}
            onChange={(label) => (label === PICK ? setPicking(true) : setAfter(label))}
            options={options.map((label) => ({ value: label, label }))}
            sheetTitle="Clear after"
            value={after}
          />
        )}
      </Field>
      <p className="tc-panel__faint tc-small">{SERVER_SEES}</p>
      <Foot
        busy={busy}
        busyLabel="Saving…"
        disabled={(!emoji && !text.trim()) || !choices}
        error={error}
        label="Save"
        left={
          status ? (
            <Button disabled={busy} onClick={submit(() => set({ emoji: '', text: '' }))} type="button" variant="quiet">
              Clear status
            </Button>
          ) : null
        }
        onCancel={onClose}
      />
    </FormDialog>
  )
}
