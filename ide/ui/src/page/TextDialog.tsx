/* One line of text asked for in a dialog: a branch name, a stash message,
   a commit author. Enter confirms, Escape cancels (the Dialog's own). */

import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, Input } from '@iii-dev/console-ui'
import { type ReactNode, useEffect, useId } from 'react'
import { useWrittenText, WrittenTextRow } from './WrittenText'
import type { Write } from './written-texts'

export interface TextDialogProps {
  open: boolean
  title: string
  description?: ReactNode
  label: string
  placeholder?: string
  initial?: string
  confirmLabel: string
  /** The line is a sentence: the phone's keyboard may capitalise and correct. */
  sentence?: boolean
  /** An empty value is allowed (it clears, or means "none"). */
  allowEmpty?: boolean
  /** Writes the text for the person when they ask for it. */
  write?: Write
  /** Extra controls under the field, e.g. an "include unversioned files" box. */
  children?: ReactNode
  onConfirm: (value: string) => void
  onCancel: () => void
}

export function TextDialog({
  open,
  title,
  description,
  label,
  placeholder,
  initial = '',
  confirmLabel,
  sentence = false,
  allowEmpty = false,
  write,
  children,
  onConfirm,
  onCancel,
}: TextDialogProps) {
  const { text: value, type: setValue, reset, isWriting, row } = useWrittenText(initial, write)
  const fieldId = useId()
  // Each opening starts from the caller's value, and closing drops an answer still to come.
  useEffect(() => {
    reset(open ? initial : '')
  }, [open, initial, reset])
  const ready = !isWriting && (allowEmpty || value.trim() !== '')
  return (
    <Dialog open={open} onOpenChange={(next) => (next ? undefined : onCancel())}>
      <DialogContent className="shui-text-dialog">
        <DialogTitle>{title}</DialogTitle>
        {description ? <DialogDescription>{description}</DialogDescription> : null}
        <form
          className="shui-text-dialog-form"
          onSubmit={(event) => {
            event.preventDefault()
            if (ready) onConfirm(value.trim())
          }}
        >
          <label className="shui-text-dialog-label" htmlFor={fieldId}>
            {label}
          </label>
          <Input
            id={fieldId}
            value={value}
            onChange={setValue}
            placeholder={placeholder}
            autoCapitalize={sentence ? 'sentences' : undefined}
            autoCorrect={sentence ? 'on' : undefined}
            readOnly={isWriting}
            aria-busy={isWriting || undefined}
            autoFocus
          />
          {row ? <WrittenTextRow {...row} /> : null}
          {/* What they choose can decide what the text is about. */}
          {children ? (
            <fieldset className="shui-written-options" disabled={isWriting}>
              {children}
            </fieldset>
          ) : null}
          <div className="shui-text-dialog-actions">
            <Button type="button" variant="secondary" size="md" onClick={onCancel}>
              Cancel
            </Button>
            <Button type="submit" variant="primary" size="md" disabled={!ready}>
              {confirmLabel}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  )
}
