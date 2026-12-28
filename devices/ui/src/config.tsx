import {
  Button,
  type ConfigFormProps,
  type ExtensionIii,
  IconButton,
  Input,
  type JsonValue,
  type SecretKeyFieldProps,
  SettingsField,
  SettingsList,
  SettingsSection,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Plus, Trash } from '@iii-workers/icons'
import { type ComponentType, useEffect, useMemo, useRef, useState } from 'react'
import { DevicesApi } from './api'
import { idFrom, secretFor } from './names'

type Entry = Record<string, JsonValue>

const entryOf = (value: JsonValue | undefined): Entry =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Entry) : {}
const textOf = (value: JsonValue | undefined) => (typeof value === 'string' ? value : '')

type Tested = { ok: boolean; text: string } | 'asking'

/** The pools: where they are, and their tokens, which the secrets worker keeps. */
export function createPoolsForm(iii: ExtensionIii, SecretField?: ComponentType<SecretKeyFieldProps>) {
  return function PoolsForm({ value, onChange, errors, focusField }: ConfigFormProps) {
    const config = entryOf(value)
    const pools = Array.isArray(config.pools) ? config.pools.map(entryOf) : []
    const api = useMemo(() => new DevicesApi(iii), [])
    const [tested, setTested] = useState<Record<string, Tested>>({})
    const [name, setName] = useState('')
    const root = useRef<HTMLDivElement>(null)

    const focus = focusField?.map(String).join('.') ?? ''
    useEffect(() => {
      if (!focus) return
      const target = root.current?.querySelector<HTMLElement>(`[data-field="${CSS.escape(focus)}"]`)
      target?.scrollIntoView({ block: 'center' })
      target?.focus()
    }, [focus])

    const save = (next: Entry[]) => onChange({ ...config, pools: next })
    const set = (index: number, key: string, next: JsonValue | undefined) =>
      save(
        pools.map((pool, i) => {
          if (i !== index) return pool
          const { [key]: _, ...rest } = pool
          return next === undefined ? rest : { ...rest, [key]: next }
        }),
      )
    const add = () => {
      const id = idFrom(
        name,
        pools.map((p) => textOf(p.id)),
      )
      save([...pools, { id, name: name.trim(), url: '', token: `secret://${secretFor(id)}` }])
      setName('')
    }
    const test = async (id: string) => {
      setTested((all) => ({ ...all, [id]: 'asking' }))
      const result = await api.test(id).then(
        (r) => ({ ok: r.ok, text: r.ok ? `It answers and has ${r.models} models.` : (r.why ?? 'It did not answer.') }),
        (error) => ({ ok: false, text: errorMessage(error) }),
      )
      setTested((all) => ({ ...all, [id]: result }))
    }

    const number = (
      index: number,
      key: string,
      label: string,
      description: string,
      usual: number,
      [min, max]: [number, number],
    ) => (
      <SettingsField
        field={`pools.${index}.${key}`}
        label={label}
        description={description}
        error={errors?.get(`/pools/${index}/${key}`)}
        controlSize="compact"
        renderControl={(props) => (
          <Input
            {...props}
            type="number"
            inputMode="numeric"
            min={min}
            max={max}
            value={typeof pools[index][key] === 'number' ? String(pools[index][key]) : ''}
            placeholder={String(usual)}
            onChange={(next) => {
              const n = Number.parseInt(next, 10)
              set(index, key, Number.isNaN(n) ? undefined : n)
            }}
          />
        )}
      />
    )

    return (
      <div className="devices-ui-config" ref={root}>
        {pools.map((pool, index) => {
          const id = textOf(pool.id)
          const result = tested[id]
          return (
            <SettingsSection
              // The index too: an id can be missing or there twice while it is wrong.
              key={`${index}/${id}`}
              title={textOf(pool.name) || id}
              action={
                <IconButton
                  label={`Remove ${textOf(pool.name) || id}`}
                  onClick={() => save(pools.filter((_, i) => i !== index))}
                >
                  <Trash size={16} aria-hidden />
                </IconButton>
              }
            >
              <SettingsList>
                <SettingsField
                  field={`pools.${index}.url`}
                  label="Address"
                  description="Of a Simlock worker or gateway. HTTPS, or this same machine."
                  error={errors?.get(`/pools/${index}/url`)}
                  layout="stacked"
                  controlSize="full"
                  renderControl={(props) => (
                    <Input
                      {...props}
                      value={textOf(pool.url)}
                      placeholder="https://simlock.example.com"
                      onChange={(next) => set(index, 'url', next)}
                      className="devices-ui-mono"
                    />
                  )}
                />
                {SecretField ? (
                  <div className="devices-ui-secret">
                    <SecretField
                      name={textOf(pool.token).replace(/^secret:\/\//i, '') || secretFor(id)}
                      label="Agent token"
                      value={textOf(pool.token) || undefined}
                      consumers={['devices']}
                      onChange={(next) => set(index, 'token', next ?? '')}
                    />
                  </div>
                ) : (
                  <SettingsField
                    field={`pools.${index}.token`}
                    label="Agent token"
                    description="Its name in the secrets worker, never the token itself."
                    error={errors?.get(`/pools/${index}/token`)}
                    layout="stacked"
                    controlSize="full"
                    renderControl={(props) => (
                      <Input
                        {...props}
                        value={textOf(pool.token)}
                        placeholder={`secret://${secretFor(id)}`}
                        onChange={(next) => set(index, 'token', next)}
                        className="devices-ui-mono"
                      />
                    )}
                  />
                )}
                {number(
                  index,
                  'max_devices',
                  'Devices at once',
                  'The pool has a limit of its own: lease.maxPerRequester.',
                  1,
                  [1, 20],
                )}
                {number(index, 'max_minutes', 'Longest time', 'Minutes. Then a device goes back.', 120, [5, 240])}
              </SettingsList>
              <div className="devices-ui-test">
                <Button variant="secondary" size="sm" disabled={result === 'asking'} onClick={() => void test(id)}>
                  {result === 'asking' ? 'Asking…' : 'Test the saved pool'}
                </Button>
                {result && result !== 'asking' ? (
                  <StatusPanel role="status" variant={result.ok ? 'success' : 'alert'} headline={result.text} />
                ) : null}
              </div>
            </SettingsSection>
          )
        })}
        <SettingsSection
          title="Add a pool"
          description="A computer with Simlock lends simulators and emulators. Its token gives a shell there: make one with the role “agent”, for this server alone."
        >
          <form
            className="devices-ui-add"
            onSubmit={(e) => {
              e.preventDefault()
              if (name.trim()) add()
            }}
          >
            <Input
              value={name}
              onChange={setName}
              placeholder="Mac mini"
              aria-label="Name of the pool"
              maxLength={64}
            />
            <Button type="submit" variant="secondary" disabled={!name.trim()}>
              <Plus size={16} aria-hidden /> Add
            </Button>
          </form>
        </SettingsSection>
      </div>
    )
  }
}
