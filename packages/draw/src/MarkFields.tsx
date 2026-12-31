/** Where words are written: a mark's note beside it, a text on its place. */

import { Trash2 } from '@iii-workers/icons'
import { type CSSProperties, type KeyboardEvent, useEffect, useRef } from 'react'
import type { DrawControls } from './controls'
import type { Mark, Size } from './marks'
import { MAX_TEXT, TEXT_FAMILY, TEXT_WEIGHT, textBlock } from './text'

/** Enter and Escape are done with the field; both keep what is written. */
function doneKey(event: KeyboardEvent<HTMLInputElement>, onDone: () => void) {
  if (event.nativeEvent.isComposing || (event.key !== 'Enter' && event.key !== 'Escape')) return
  // With ⌘ or Ctrl, Enter is the page's (it sends).
  if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) return
  event.preventDefault()
  event.stopPropagation()
  onDone()
}

interface NoteFieldProps {
  controls: Pick<DrawControls, 'IconButton' | 'Input'>
  mark: Mark
  number: number
  onNote(note: string): void
  onRemove(): void
  onDone(): void
}

/** The note beside its mark: on the side with room, under it (or over it) in a
 * narrow pane. */
export function NoteField({ controls, mark, number, onNote, onRemove, onDone }: NoteFieldProps) {
  const { IconButton, Input } = controls
  const fieldRef = useRef<HTMLInputElement>(null)
  // Runs after the pointer handlers, so the caret stays here.
  useEffect(() => fieldRef.current?.focus(), [])
  return (
    <fieldset
      data-annotation-callout={mark.id}
      data-side={mark.x < 0.5 ? 'right' : 'left'}
      data-under={mark.y < 0.6 || undefined}
      className="iii-draw-note"
      style={{ '--mark-x': `${mark.x * 100}%`, '--mark-y': `${mark.y * 100}%` } as CSSProperties}
      aria-label={`note for mark ${number}`}
    >
      <Input
        ref={fieldRef}
        value={mark.note}
        onChange={onNote}
        onKeyDown={(event) => doneKey(event, onDone)}
        placeholder="What about this?"
        aria-label={`note for mark ${number}`}
      />
      <IconButton label={`remove mark ${number}`} onClick={onRemove}>
        <Trash2 size={16} aria-hidden />
      </IconButton>
      {mark.label ? (
        <span className="iii-draw-label" title={mark.label}>
          {mark.label}
        </span>
      ) : null}
    </fieldset>
  )
}

interface TextFieldProps {
  mark: Mark
  view: Size
  onText(text: string): void
  onDone(): void
}

/** The text while it is written, where it will stand and as large. */
export function TextField({ mark, view, onText, onDone }: TextFieldProps) {
  const fieldRef = useRef<HTMLInputElement>(null)
  useEffect(() => fieldRef.current?.focus(), [])
  const { left, top, size } = textBlock(mark, view)
  return (
    <input
      ref={fieldRef}
      data-annotation-callout={mark.id}
      className="iii-draw-field"
      style={
        {
          '--text-x': `${(left / view.width) * 100}%`,
          '--text-y': `${(top / view.height) * 100}%`,
          '--text-size': size / view.width,
          color: mark.color,
          fontFamily: TEXT_FAMILY,
          fontWeight: TEXT_WEIGHT,
        } as CSSProperties
      }
      value={mark.text ?? ''}
      size={Math.max(4, (mark.text ?? '').length)}
      maxLength={MAX_TEXT}
      enterKeyHint="done"
      autoComplete="off"
      placeholder="Text"
      aria-label="text on the picture"
      onChange={(event) => onText(event.currentTarget.value)}
      onKeyDown={(event) => doneKey(event, onDone)}
    />
  )
}
