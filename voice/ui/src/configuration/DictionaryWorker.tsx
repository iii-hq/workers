import { type ConfigFormProps, Input, SettingsField } from '@iii-dev/console-ui'
import { dictionarySetting, type JsonObject, setPath, stringAt } from '../lib/config'

export type InvalidWorker = { draft: JsonObject; raw: string }

type Props = Pick<ConfigFormProps, 'value' | 'onChange'> & {
  invalid: InvalidWorker | null
  onInvalid: (next: InvalidWorker | null) => void
}

export function DictionaryWorker({ value, onChange, invalid, onInvalid }: Props) {
  // Reset, save and external changes replace the host draft without remounting.
  const rejected = invalid?.draft === value ? invalid.raw : undefined
  return (
    <SettingsField
      label="Trusted worker"
      description="Leave blank to turn off. This worker can change dictated text in any app, including terminals. Its words may go to your transcription provider."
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
