/** The settings of the chat-client worker, in the ADE's settings page. */

import {
  type ConfigFormProps,
  Input,
  type JsonValue,
  SettingsField,
  SettingsList,
  SettingsSection,
} from '@iii-dev/console-ui'
import { useEffect, useRef } from 'react'

type Values = Record<string, JsonValue>

const valuesOf = (value: JsonValue | undefined): Values =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Values) : {}

export function SettingsForm({ value, onChange, errors, focusField }: ConfigFormProps) {
  const root = useRef<HTMLDivElement>(null)
  const values = valuesOf(value)
  const wanted = focusField?.map(String).join('.') ?? ''
  useEffect(() => {
    if (!wanted) return
    const target = root.current?.querySelector<HTMLElement>(`[data-field="${CSS.escape(wanted)}"]`)
    target?.scrollIntoView({ block: 'center' })
    target?.focus()
  }, [wanted])

  const text = (key: string, label: string, description: string, placeholder: string) => (
    <SettingsField
      description={description}
      error={errors?.get(`/${key}`)}
      field={key}
      label={label}
      renderControl={(props) => (
        <Input
          {...props}
          autoComplete="off"
          onChange={(next) => {
            const { [key]: _, ...others } = values
            onChange(next.trim() ? { ...others, [key]: next } : others)
          }}
          placeholder={placeholder}
          spellCheck={false}
          value={typeof values[key] === 'string' ? (values[key] as string) : ''}
        />
      )}
    />
  )

  return (
    <div ref={root}>
      <SettingsSection
        description="Which team's chat this machine opens, and where it keeps its copy."
        title="Team chat"
      >
        <SettingsList>
          {text(
            'server',
            'Team',
            'Only for a machine that is on several teams: the address of the one to open. The chat sets it when you choose a team there.',
            'The only one',
          )}
          {text(
            'data_path',
            'Folder',
            "This machine's copy of the messages. Another folder is used from the next start of the worker, and does not take the messages along.",
            'data/chat-client',
          )}
        </SettingsList>
      </SettingsSection>
    </div>
  )
}
