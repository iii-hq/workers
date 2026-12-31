import { Input, SettingsField, SettingsList } from '@iii-dev/console-ui'
import { type Draft, Fold, ModelFields, TextField } from './fields'
import type { Kind } from './live'
import { kindLabel, kindNote } from './names'
import { CHAT, isChanged, kindPath, kindText, putInstructions, sameAs, TITLE, textWhenEmpty } from './rules'
import { errorAt, type Path, putNumber, textAt } from './value'

/** One kind of text, in general (`base` is empty) or in one project. */
export function KindCard({ kind, base, linked, ...draft }: Draft & { kind: Kind; base: Path; linked?: string }) {
  const { value } = draft
  const path = kindPath(base, kind.id)
  // Only the general title instructions had a field of their own.
  const old = kind.id === TITLE && base.length === 0 ? 'title_instructions' : undefined
  return (
    <Fold
      title={kindLabel(kind)}
      note={kindNote(kind)}
      changed={isChanged(value, base, kind.id)}
      wrong={errorAt(draft.errors, path) !== undefined}
      link={old ? { field: old, asked: linked === old } : undefined}
    >
      {() => <KindFields {...draft} kind={kind} base={base} path={path} />}
    </Fold>
  )
}

function KindFields({ kind, base, path, ...draft }: Draft & { kind: Kind; base: Path; path: Path }) {
  const { value, onChange, errors } = draft
  const isTitle = kind.id === TITLE || kind.id === CHAT
  const length = [...path, 'max_chars']
  const brought = kind.defaults?.max_chars
  return (
    <SettingsList className="llmr-txt-inner">
      <ModelFields
        {...draft}
        base={path}
        // In one place it can be another one, which this list doesn't say.
        asked={base.length === 0 ? kind.asks?.[0] : undefined}
        empty={{
          model: sameAs(value, base, kind.id, 'model'),
          thinking: { label: sameAs(value, base, kind.id, 'thinking') },
        }}
      />
      <TextField
        {...draft}
        label="Your instructions"
        path={[...path, 'instructions']}
        description="They are added to the built-in ones and win where the two differ."
        whenEmpty={textWhenEmpty(value, base, kind.id, 'instructions')}
        always={kind.defaults?.instructions}
        text={kindText(value, base, kind.id, 'instructions')}
        onText={(text) => onChange(putInstructions(value, base, kind.id, text))}
      />
      <TextField
        {...draft}
        label="Template"
        path={[...path, 'template']}
        description="An example text. Every new text gets the same parts in the same order."
        whenEmpty={textWhenEmpty(value, base, kind.id, 'template') || (kind.defaults?.template ?? undefined)}
      />
      <SettingsField
        label="Longest length"
        field={length.join('.')}
        description={
          isTitle ? 'In characters. A title never gets longer than 60.' : 'In characters. A longer text is cut.'
        }
        error={errorAt(errors, length)}
        controlSize="compact"
        renderControl={(props) => (
          <Input
            {...props}
            inputMode="numeric"
            placeholder={textWhenEmpty(value, base, kind.id, 'max_chars') || (brought ? String(brought) : 'No limit')}
            value={textAt(value, length)}
            onChange={(text) => onChange(putNumber(value, length, text))}
          />
        )}
      />
    </SettingsList>
  )
}
