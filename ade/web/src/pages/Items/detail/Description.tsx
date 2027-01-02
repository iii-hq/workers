// From T3 Code (MIT), see ade/NOTICE.
import { EditButton } from './EditButton'
import { DESCRIPTION, useEdit } from './edits'
import {
  asEdited,
  descriptionField,
  editableText,
  editOf,
} from './files/actions'
import { useItemActions } from './item-actions'
import { isBlank, SaidText } from './SaidText'
import { Section } from './Section'
import { TextEditor } from './TextEditor'

/** Can be changed only where `edit` names it: never after a cut text. */
export function Description() {
  const { answer, drafts, save } = useItemActions()
  const { body, can } = answer
  const { edit: typed, ...typing } = useEdit(drafts, DESCRIPTION)
  const edit = editOf(can, 'text')
  const field = edit && descriptionField(edit)
  const words = editableText(body, edit, field)
  const offered = words === undefined ? undefined : edit
  return (
    <Section title="Description">
      {typed ? (
        <TextEditor
          {...typed}
          label="Description"
          now={asEdited(body, words)}
          edit={offered}
          allowEmpty
          onChange={typing.write}
          onCancel={typing.cancel}
          onSave={(edit, text) =>
            field &&
            void save(edit, { [field]: text }, undefined, () =>
              typing.saved(text),
            )
          }
        />
      ) : (
        <div className="group flex min-w-0 items-start gap-1">
          {isBlank(body) ? (
            <p className="flex-1 text-xs text-ink-faint">
              There is no description.
            </p>
          ) : (
            <SaidText text={body} className="flex-1" />
          )}
          <EditButton
            action={offered}
            label="Edit the description"
            onClick={() => typing.begin(words ?? '')}
          />
        </div>
      )}
    </Section>
  )
}
