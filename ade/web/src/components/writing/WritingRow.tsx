import { Button } from '@/components/shadcn/button'
import { goesTo, useWriter, writerName } from './use-writer'
import type { Writing } from './use-writing'

/**
 * Under a box, inside its form: has a text written into it, changes a written
 * one and takes it back. Without a router that writes only the way back stays.
 */
export function WritingRow({
  writing,
  kind,
  scope,
}: {
  writing: Writing
  /**
   * The kind of text, and where it belongs: they decide which models get it.
   * `null` while it isn't known where.
   */
  kind: string
  scope?: readonly string[] | null
}) {
  const writer = useWriter(kind, scope)
  const { canUndo, error, isLocked, isWriting, isWritten, model } = writing
  if (!writer && !canUndo && !error && !isWriting) return null

  /** Back to the box once a text is there. Not from somewhere the person has gone meanwhile. */
  const ask = async (
    button: HTMLButtonElement,
    change?: 'shorter' | 'again',
  ) => {
    const isDone = await writing.generate(change)
    if (isDone && button.ownerDocument.activeElement === button)
      boxOf(button)?.focus()
  }
  return (
    <div className="space-y-1">
      <div className="flex flex-wrap items-center gap-1">
        {/* One button in three states, so that it keeps the focus. */}
        {writer || isWriting ? (
          <Button
            size="xs"
            variant="quiet"
            disabled={isLocked}
            onClick={({ currentTarget }) => {
              if (isWriting) writing.stop()
              else void ask(currentTarget, isWritten ? 'again' : undefined)
            }}
          >
            {isWriting ? 'Stop' : isWritten ? 'Try again' : 'Generate'}
          </Button>
        ) : null}
        {writer && isWritten ? (
          <Button
            size="xs"
            variant="quiet"
            focusableWhenDisabled
            disabled={isLocked || isWriting}
            onClick={({ currentTarget }) => void ask(currentTarget, 'shorter')}
          >
            Shorter
          </Button>
        ) : null}
        {canUndo ? (
          <Button
            size="xs"
            variant="quiet"
            focusableWhenDisabled
            disabled={isLocked || isWriting}
            onClick={({ currentTarget }) => {
              const box = boxOf(currentTarget)
              // The button leaves with the last step, and must not take the focus with it.
              if (!writing.undo()) box?.focus()
            }}
          >
            {isWritten ? 'Undo' : 'Restore draft'}
          </Button>
        ) : null}
        <span
          className="text-xs text-ink-faint"
          title={isWritten ? (model ?? undefined) : writer?.asks?.join(', ')}
        >
          {isWriting
            ? 'Writing…'
            : model
              ? `Written by ${writerName(model)}`
              : isWritten || !writer
                ? null
                : goesTo(writer)}
        </span>
        <span role="status" className="sr-only">
          {isWriting ? 'Writing' : writing.said}
        </span>
      </div>
      {error ? (
        <p role="alert" className="text-xs text-warn-strong wrap-anywhere">
          {error}
        </p>
      ) : null}
    </div>
  )
}

const boxOf = (button: HTMLButtonElement) =>
  button.form?.querySelector<HTMLElement>('textarea, input')
