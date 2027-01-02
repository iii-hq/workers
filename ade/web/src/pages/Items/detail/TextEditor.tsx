import { type ReactNode, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Textarea } from '@/components/shadcn/textarea'
import type { ItemAction, ItemText } from '../types'
import { Also } from './Also'
import { lines } from './edits'
import { useItemActions } from './item-actions'

/** What a service does to a text by itself is no change by somebody. */
const plain = (text: string) => lines(text).trimEnd()

/**
 * Markdown that was there already, to be changed and saved. It stays open
 * while it can't be saved, so that the person can copy what was typed.
 */
export function TextEditor({
  from,
  text,
  isUntouched,
  label,
  now,
  edit,
  allowEmpty = false,
  help,
  onChange,
  onSave,
  onCancel,
}: {
  /** What it said when it was opened, and what is typed now. */
  from: string
  text: string
  /** Nothing is lost when it is closed. */
  isUntouched: boolean
  label: string
  /** What it says by now, also when somebody else has changed it. */
  now: ItemText | null | undefined
  /** `undefined` when it can't be changed any more. */
  edit: ItemAction | undefined
  allowEmpty?: boolean
  /** Below the field, while it can be saved. */
  help?: ReactNode
  onChange: (text: string) => void
  onSave: (edit: ItemAction, text: string) => void
  onCancel: () => void
}) {
  const { busy, service } = useItemActions()
  // One of these can be there although no answer came.
  const [sent, setSent] = useState<string[]>([])
  const theirs = now?.value ?? ''
  const isChanged = ![from, text, ...sent].some((known) =>
    now?.cut
      ? plain(known).startsWith(plain(theirs))
      : plain(known) === plain(theirs),
  )
  const why = now?.cut
    ? `The text there is too long to be read whole here, so saving would delete the rest. Copy yours and change it on ${service}.`
    : edit
      ? edit.blocked?.why
      : `It can't be changed here any more. Copy yours, or look at it on ${service}.`
  const ready =
    !busy && !why && text !== lines(theirs) && (allowEmpty || !!text.trim())
  return (
    <form
      className="min-w-0 space-y-2"
      onSubmit={(event) => {
        event.preventDefault()
        if (!ready || !edit) return
        setSent((before) => [...before, text])
        onSave(edit, text)
      }}
    >
      <Textarea
        // Not when it comes back with what was typed before.
        autoFocus={isUntouched}
        dir="auto"
        aria-label={label}
        className="max-h-96 min-h-24"
        disabled={!!busy}
        value={text}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key !== 'Escape' || !isUntouched) return
          event.stopPropagation()
          onCancel()
        }}
      />
      {why ? null : help}
      {isChanged ? (
        <div className="space-y-1 text-xs">
          <p role="status" className="text-warn-strong">
            Somebody has changed this text since you opened it.
            {why ? '' : ' Saving replaces theirs.'}
          </p>
          <details>
            <summary className="cursor-pointer py-1 text-ink-faint hover:text-ink">
              {now?.cut ? 'Show the start of theirs' : 'Show theirs'}
            </summary>
            {theirs.trim() ? (
              <Textarea
                readOnly
                dir="auto"
                aria-label="Theirs"
                className="max-h-60"
                value={theirs}
              />
            ) : (
              <p>It is empty now.</p>
            )}
          </details>
        </div>
      ) : null}
      {why ? (
        <p role="status" className="text-xs text-warn-strong">
          {why}
        </p>
      ) : null}
      <Also action={edit} />
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="ghost" disabled={!!busy} onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" size="sm" disabled={!ready}>
          {busy ? 'Saving…' : 'Save'}
        </Button>
      </div>
    </form>
  )
}
