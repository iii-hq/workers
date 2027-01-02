import {
  type ConfigFormProps,
  Input,
  type JsonValue,
  SettingsField,
  SettingsList,
  SettingsSection,
  Switch,
} from '@iii-dev/console-ui'
import { formatDuration } from '@iii-dev/console-ui/format'
import { useEffect, useRef } from 'react'

type Draft = Record<string, JsonValue>

/** Defaults mirror `WorkerConfig::default()` in src/config.rs. */
const DEFAULTS = {
  data_dir: 'data/ios-simulator',
  max_booted: 3,
  max_booted_per_tenant: 2,
  max_devices_per_tenant: 10,
  idle_shutdown_minutes: 30,
  chat_hold_minutes: 10,
  memory_per_device_mb: 1500,
  min_free_disk_gb: 5,
  max_media_gb: 5,
  stream_fps: 30,
  stream_max_dimension: 1000,
  stream_quality: 70,
  max_recording_seconds: 600,
} as const

function draftOf(value: JsonValue): Draft {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Draft) : {}
}

/** Set a key, or delete it (restoring the default) when `next` is undefined. */
function withKey(value: JsonValue, key: string, next: JsonValue | undefined): Draft {
  const copy = { ...draftOf(value) }
  if (next === undefined) delete copy[key]
  else copy[key] = next
  return copy
}

export function IosSimulatorConfigForm({ value, onChange, errors, focusField }: ConfigFormProps) {
  const draft = draftOf(value)
  const rootRef = useRef<HTMLDivElement>(null)

  const focusKey = focusField?.map(String).join('.') ?? ''
  useEffect(() => {
    if (!focusKey) return
    const target = rootRef.current?.querySelector<HTMLElement>(`[data-field="${CSS.escape(focusKey)}"]`)
    target?.scrollIntoView({ block: 'center' })
    target?.focus()
  }, [focusKey])

  const text = (key: string, label: string, description: string, placeholder: string) => (
    <SettingsField
      field={key}
      label={label}
      description={description}
      error={errors?.get(`/${key}`)}
      layout="stacked"
      controlSize="full"
      renderControl={(props) => (
        <Input
          {...props}
          value={typeof draft[key] === 'string' ? (draft[key] as string) : ''}
          placeholder={placeholder}
          onChange={(next) => onChange(withKey(value, key, next.trim() ? next : undefined))}
          className="ios-ui-mono"
        />
      )}
    />
  )

  const toggle = (key: string, label: string, description: string, fallback: boolean) => (
    <SettingsField
      field={key}
      label={label}
      description={description}
      error={errors?.get(`/${key}`)}
      layout="inline"
      controlSize="fit"
      renderControl={(props) => (
        <Switch
          {...props}
          checked={typeof draft[key] === 'boolean' ? (draft[key] as boolean) : fallback}
          onChange={(e) => onChange(withKey(value, key, e.currentTarget.checked))}
        />
      )}
    />
  )

  const number = (
    key: keyof typeof DEFAULTS,
    label: string,
    description: string,
    [min, max]: [number, number],
    echo?: (n: number) => string,
  ) => {
    const current = typeof draft[key] === 'number' ? (draft[key] as number) : undefined
    const shown = current ?? (DEFAULTS[key] as number)
    return (
      <SettingsField
        field={key}
        label={label}
        description={echo ? `${description} ${echo(shown)}.` : description}
        error={errors?.get(`/${key}`)}
        controlSize="compact"
        renderControl={(props) => (
          <Input
            {...props}
            type="number"
            inputMode="numeric"
            min={min}
            max={max}
            value={current === undefined ? '' : String(current)}
            placeholder={String(DEFAULTS[key])}
            onChange={(next) => {
              const n = Number.parseInt(next, 10)
              onChange(withKey(value, key, next.trim() === '' || Number.isNaN(n) ? undefined : n))
            }}
          />
        )}
      />
    )
  }

  return (
    <div className="ios-ui-config" ref={rootRef}>
      <SettingsSection
        title="Storage"
        description="Where simulators and media live."
      >
        <SettingsList>
          {text(
            'data_dir',
            'Data folder',
            'Relative to the project folder.',
            DEFAULTS.data_dir,
          )}
          {text(
            'developer_dir',
            'Xcode developer directory',
            'Empty uses the Xcode from xcode-select.',
            'xcode-select -p',
          )}
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        title="Tenancy"
        description="Each tenant sees only its own simulators."
      >
        <SettingsList>
          {toggle(
            'share_system_devices',
            'Default tenant uses this Mac’s simulators',
            'Uses the simulators Xcode shows. Turn off on a shared Mac.',
            true,
          )}
          {toggle(
            'require_tenant',
            'Require a tenant on every call',
            'Rejects calls without a tenant. Turn on when serving an API.',
            false,
          )}
        </SettingsList>
      </SettingsSection>

      <SettingsSection title="Capacity" description="Each booted simulator uses memory.">
        <SettingsList>
          {number('max_booted', 'Booted at once, whole Mac', 'Across every tenant.', [1, 64])}
          {number('max_booted_per_tenant', 'Booted at once, per tenant', 'Keeps one tenant from taking every slot.', [
            1, 64,
          ])}
          {number('max_devices_per_tenant', 'Simulators per tenant', 'Created through this worker.', [1, 500])}
          {number('idle_shutdown_minutes', 'Shut down unused ones after', 'Minutes, and only what an agent booted. 0 never.', [
            0, 10080,
          ])}
          {number('chat_hold_minutes', 'A chat keeps a simulator for', 'Minutes after its agent last did something. 0 lets every chat act at any time.', [
            0, 1440,
          ])}
          {number('memory_per_device_mb', 'Free memory to boot', 'MB. 0 doesn’t look.', [0, 65536])}
          {number('min_free_disk_gb', 'Room to keep on the disk', 'GB. 0 doesn’t look.', [0, 1024])}
          {number('max_media_gb', 'Screenshots and recordings', 'GB together. 0 has no limit.', [0, 1024])}
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        title="Live view"
        description="Applies the next time a live view starts."
      >
        <SettingsList>
          {number('stream_fps', 'Frame rate', 'Frames per second at most.', [1, 60])}
          {number('stream_max_dimension', 'Frame size', 'Longest edge in pixels. Touch keeps full resolution.', [
            240, 4096,
          ])}
          {number('stream_quality', 'JPEG quality', '1–100.', [1, 100])}
        </SettingsList>
      </SettingsSection>

      <SettingsSection title="Recording">
        <SettingsList>
          {number(
            'max_recording_seconds',
            'Longest recording',
            'Recordings stop by themselves after',
            [5, 7200],
            (s) => formatDuration(s * 1000),
          )}
        </SettingsList>
      </SettingsSection>
    </div>
  )
}
