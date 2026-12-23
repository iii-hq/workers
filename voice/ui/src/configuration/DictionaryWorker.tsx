import { type ConfigFormProps, Input, type JsonValue, SettingsField } from '@iii-dev/console-ui'
import { dictionarySetting, type JsonObject, setPath, stringAt } from '../lib/config'

export type InvalidWorker = { draft: JsonObject; raw: string }

type Props = Pick<ConfigFormProps, 'value' | 'onChange'> & {
  invalid: InvalidWorker | null
  onInvalid: (next: InvalidWorker | null) => void
}

export function editVoiceSetting(
  { value, onChange, invalid, onInvalid }: Props,
  path: readonly string[],
  next: JsonValue | undefined,
) {
  const draft = setPath(value, path, next)
  // Carry the warning through local edits only. Never revive it after a host reset.
  if (invalid?.draft === value && path[0] !== 'dictionary') onInvalid({ ...invalid, draft })
  onChange(draft)
}

export function DictionaryWorker({ value, onChange, invalid, onInvalid }: Props) {
  // Reset, save and external changes replace the host draft without remounting.
  const rejected = invalid?.draft === value ? invalid.raw : undefined
  return (
    <SettingsField
      label="Trusted worker"
      description="Leave blank to turn off. This worker can change dictation in any app, including terminals, and what voice calls send to the agent. Its words may go to your transcription provider."
      error={rejected && 'Dictionary off in this draft. Enter a plain worker name without spaces, control characters, the iii-cli: prefix or a function suffix.'}
      renderControl={(control) => (
        <Input
          {...control}
          value={rejected ?? stringAt(value, ['dictionary', 'worker'])}
          onChange={(raw) => {
            const setting = dictionarySetting(raw)
            const draft = setPath(value, ['dictionary'], setting ?? undefined)
            onInvalid(setting === null ? { draft, raw } : null)
            onChange(draft)
          }}
          preserveCase
        />
      )}
    />
  )
}
