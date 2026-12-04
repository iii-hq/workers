import type { Meta, StoryObj } from '@storybook/react-vite'
import { useState } from 'react'
import { Checkbox } from './Checkbox'
import { Input } from './Input'
import { SettingsField, SettingsList, SettingsSection } from './Settings'
import { Switch } from './Switch'

/* Settings.stories covers Section/List/Row; this file is the labelled field
   that owns ids, error wiring and control widths. */
function Form({ error }: { error?: string }) {
  const [name, setName] = useState('browser')
  const [port, setPort] = useState('9222')
  const [headless, setHeadless] = useState(true)
  const [notes, setNotes] = useState('')
  return (
    <div className="max-w-2xl">
      <SettingsSection
        title="Browser worker"
        description="Each field renders its control at the width its value deserves."
      >
        <SettingsList>
          <SettingsField
            label="Worker name"
            description="Shown in the sidebar and in trace attribution."
            field="browser.name"
            error={error}
            renderControl={(props) => (
              <Input {...props} value={name} onChange={setName} />
            )}
          />
          <SettingsField
            label="Debug port"
            meta="compact"
            controlSize="compact"
            renderControl={(props) => (
              <Input
                {...props}
                value={port}
                onChange={setPort}
                inputMode="numeric"
              />
            )}
          />
          <SettingsField
            label="Headless"
            description="Run Chromium without a window."
            layout="inline"
            controlSize="fit"
            renderControl={(props) => (
              <Switch
                {...props}
                checked={headless}
                onChange={(event) => setHeadless(event.currentTarget.checked)}
              />
            )}
          />
          <SettingsField
            label="Launch notes"
            controlSize="full"
            layout="stacked"
            renderControl={(props) => (
              <Input
                {...props}
                value={notes}
                onChange={setNotes}
                placeholder="Free text, full width"
              />
            )}
          />
        </SettingsList>
      </SettingsSection>
    </div>
  )
}

const meta = {
  title: 'UI/SettingsField',
  component: Form,
  parameters: { layout: 'padded' },
} satisfies Meta<typeof Form>

export default meta
type Story = StoryObj<typeof meta>

/** `fit`, `compact`, `default` and `full` control widths side by side. */
export const ControlSizes: Story = {}

/** `error` renders under the meta slot and marks the control `aria-invalid`. */
export const WithError: Story = {
  args: { error: 'A worker with this name already exists.' },
}

/* A bare checkbox or switch is a toggle: it keeps the trailing edge beside
   its label at every width, never a row under the description. */
function Toggles() {
  const [flags, setFlags] = useState({
    route: false,
    detect: true,
    wide: false,
  })
  const rows = [
    [
      'route',
      'Route by state language',
      'Evaluations without an explicit model go to the multilingual checkpoint when the state is not English, each when that checkpoint is loaded.',
    ],
    [
      'detect',
      'Detect typed-decisions workflows',
      'Evaluations whose question ids form one of four workflows go to the typed checkpoint.',
    ],
  ] as const
  const form = (
    <SettingsSection
      title="Routing"
      description="Routing flags hot-reload for new calls."
    >
      <SettingsList>
        {rows.map(([key, label, description]) => (
          <SettingsField
            key={key}
            label={label}
            description={description}
            renderControl={(props) => (
              <Checkbox
                {...props}
                aria-label={label}
                checked={flags[key]}
                onChange={(event) =>
                  setFlags({ ...flags, [key]: event.currentTarget.checked })
                }
              />
            )}
          />
        ))}
        <SettingsField
          label="Wide choices as a tournament"
          description="A choice of more than 16 options is asked in groups of 16, then once more over the group winners."
          renderControl={(props) => (
            <Switch
              {...props}
              checked={flags.wide}
              onChange={(event) =>
                setFlags({ ...flags, wide: event.currentTarget.checked })
              }
            />
          )}
        />
      </SettingsList>
    </SettingsSection>
  )
  return (
    <div className="flex flex-col gap-8">
      <div className="max-w-2xl">{form}</div>
      <div className="max-w-sm">{form}</div>
    </div>
  )
}

/** Bare checkboxes and switches, wide and narrow: always on the trailing edge. */
export const ToggleRows: Story = { render: () => <Toggles /> }
