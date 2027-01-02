// From T3 Code (MIT), see ade/NOTICE.
import { Button } from '@/components/shadcn/button'
import { Input } from '@/components/shadcn/input'
import { Also } from './Also'
import { EditButton } from './EditButton'
import { TITLE, useEdit } from './edits'
import { editOf, titleField } from './files/actions'
import { useItemActions } from './item-actions'

/** The title, which can be changed in its place where the service allows it. */
export function TitleEditor() {
  const { answer, busy, drafts, save: send, service } = useItemActions()
  const { title } = answer.item
  const { edit: typed, ...typing } = useEdit(drafts, TITLE)
  const edit = editOf(answer.can, 'title')

  if (!typed)
    return (
      <div className="group flex min-h-6 min-w-0 items-start gap-1">
        <h2
          dir="auto"
          className="min-w-0 flex-1 text-base leading-snug font-semibold wrap-anywhere"
        >
          {title}
        </h2>
        <EditButton
          action={edit}
          label="Edit the title"
          onClick={() => typing.begin(title)}
        />
      </div>
    )

  const next = typed.text.trim()
  const why = edit
    ? edit.blocked?.why
    : `It can't be changed here any more. Copy yours, or look at it on ${service}.`
  const save = () => {
    if (next === title) typing.cancel()
    else if (edit)
      void send(edit, { [titleField(edit) ?? 'title']: next }, undefined, () =>
        typing.saved(next),
      )
  }
  return (
    <form
      className="flex flex-wrap items-center justify-end gap-2"
      onSubmit={(event) => {
        event.preventDefault()
        if (!busy && !why && next) save()
      }}
    >
      <Input
        autoFocus={typed.text === typed.from}
        dir="auto"
        aria-label="Title"
        className="min-w-48 flex-1"
        disabled={!!busy}
        value={typed.text}
        onChange={(event) => typing.write(event.target.value)}
        onKeyDown={(event) => {
          if (event.key !== 'Escape') return
          event.stopPropagation()
          // What was written stays; "Cancel" throws it away.
          if (typed.text === typed.from) typing.cancel()
          else event.currentTarget.blur()
        }}
      />
      {title !== typed.from && title !== next ? (
        <p
          role="status"
          className="w-full text-xs text-warn-strong wrap-anywhere"
        >
          The title is “{title}” by now.{why ? '' : ' Saving replaces it.'}
        </p>
      ) : null}
      {why ? (
        <p role="status" className="w-full text-xs text-warn-strong">
          {why}
        </p>
      ) : null}
      <Also action={edit} className="w-full" />
      <Button
        size="sm"
        variant="ghost"
        disabled={!!busy}
        onClick={typing.cancel}
      >
        Cancel
      </Button>
      <Button type="submit" size="sm" disabled={!!busy || !!why || !next}>
        {busy ? 'Saving…' : 'Save'}
      </Button>
    </form>
  )
}
