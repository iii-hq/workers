/** What the dialogs of the chat share: one thing to send, and what went wrong said over the buttons. */

import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, useConfirm } from '@iii-dev/console-ui'
import { type FormEvent, type KeyboardEvent, type ReactNode, useId, useState } from 'react'
import { say } from './say'

export function useSubmit(onDone: () => void) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const submit = (what: () => Promise<unknown>) => async (e: FormEvent) => {
    e.preventDefault()
    // A dialog that a field opened stands in the field's form for React: that one would send what is written there.
    e.stopPropagation()
    if (busy) return
    setBusy(true)
    setError(null)
    try {
      await what()
      onDone()
    } catch (e) {
      setError(say(e))
    } finally {
      setBusy(false)
    }
  }
  return { busy, error, submit }
}

/**
 * For a form that stands in a panel and in no dialog: Escape ends it, and not the panel around it. What was changed in
 * it is asked for first. Draw `dialog` beside the form.
 */
export function useEscape(changed: boolean, onEnd: () => void) {
  const { confirm, dialog } = useConfirm()
  const onKeyDown = async (e: KeyboardEvent<HTMLElement>) => {
    if (e.key !== 'Escape' || e.defaultPrevented || e.nativeEvent.isComposing) return
    e.preventDefault()
    // The question that comes up would take the same key for an answer.
    e.stopPropagation()
    const field = e.target as HTMLElement
    const ends =
      !changed ||
      (await confirm({
        title: 'Discard what you changed?',
        confirmLabel: 'Discard',
        cancelLabel: 'Go on editing',
      }))
    if (ends) onEnd()
    else field.focus()
  }
  return { onKeyDown, dialog }
}

export function Foot({
  error,
  busy,
  label,
  busyLabel,
  disabled,
  onCancel,
  left,
}: {
  error: string | null
  busy: boolean
  label: string
  busyLabel: string
  disabled: boolean
  onCancel: () => void
  /** What takes away instead of setting, such as "Clear status". */
  left?: ReactNode
}) {
  return (
    <>
      {error ? (
        <p className="tc-form__error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="tc-form__foot">
        {left ? <span className="tc-form__left">{left}</span> : null}
        <Button onClick={onCancel} type="button" variant="secondary">
          Cancel
        </Button>
        <Button disabled={busy || disabled} type="submit" variant="primary">
          {busy ? busyLabel : label}
        </Button>
      </div>
    </>
  )
}

export function Field({
  label,
  hint,
  children,
}: {
  label: string
  hint?: ReactNode
  children: (id: string) => ReactNode
}) {
  const id = useId()
  return (
    <div className="tc-field">
      <label htmlFor={id}>{label}</label>
      {children(id)}
      {hint ? <p>{hint}</p> : null}
    </div>
  )
}

/** A dialog with one form in it. */
export function FormDialog({
  title,
  about,
  onClose,
  onSubmit,
  children,
}: {
  title: string
  about?: ReactNode
  onClose: () => void
  onSubmit: (e: FormEvent) => void
  children: ReactNode
}) {
  return (
    <Dialog onOpenChange={(open) => !open && onClose()} open>
      <DialogContent className="tc-dialog">
        <DialogTitle>{title}</DialogTitle>
        {about ? <DialogDescription>{about}</DialogDescription> : null}
        <form className="tc-form" onSubmit={onSubmit}>
          {children}
        </form>
      </DialogContent>
    </Dialog>
  )
}
