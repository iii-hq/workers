import {
  Checkbox,
  Chip,
  type ConfigFormProps,
  type ExtensionIii,
  Input,
  Select,
  SettingsField,
  SettingsList,
  SettingsSection,
  StatusPanel,
} from '@iii-dev/console-ui'
import { useCallback, useEffect, useRef, useState } from 'react'

const MODELS = [
  { value: 'laya', label: 'laya', description: 'English · 512 tokens' },
  { value: 'laya-multilingual', label: 'laya-multilingual', description: '100+ languages · 1024 tokens' },
  { value: 'laya-typed-decisions', label: 'laya-typed-decisions', description: 'Typed-decision workflows · 1024 tokens' },
]
const DEFAULT_MODEL = 'laya'
const routingFlags = [
  { field: 'auto_route', fallback: false, label: 'Route by state language', description: 'Sends non-English text to laya-multilingual when it is loaded.' },
  { field: 'auto_task_detection', fallback: false, label: 'Detect typed-decisions workflows', description: 'Sends known workflows to laya-typed-decisions. Preload it first.' },
  { field: 'choice_tournament', fallback: false, label: 'Wide choices as a tournament', description: 'Asks about more than 16 options in rounds of 16. More accurate, a bit slower.' },
]
const limitFields = [
  { field: 'batch_questions', label: 'Questions per batch', fallback: 16, description: 'Empty means 16. 1024-token checkpoints take at most 8.' },
  { field: 'max_request_bytes', label: 'Maximum request bytes', fallback: 8388608, description: 'Largest request in bytes. Empty means 8 MiB.' },
  { field: 'max_timeout_ms', label: 'Maximum timeout (ms)', fallback: 300000, description: 'Longest a call may wait. Empty means 5 minutes.' },
]
const knownFields = ['model', 'threads', 'gpu_layers', 'preload', ...routingFlags.map(({ field }) => field), ...limitFields.map(({ field }) => field)]

interface ModelCard {
  name: string
  description: string
  release_date: string
  context_window?: number
}
type ModelsReply = { status: 'ok'; models: ModelCard[] } | { status: 'error'; code: string }
type Engine = Pick<ExtensionIii, 'call'>

/** What the running worker loaded; throws the typed code on refusal. */
export async function loadedModel(iii: Engine): Promise<ModelCard> {
  const reply = await iii.call<ModelsReply>('judge-laya::models::list', { timeout_ms: 15_000 }, { timeoutMs: 20_000 })
  if (reply?.status === 'ok' && reply.models?.[0]) return reply.models[0]
  throw new Error(reply?.status === 'error' && reply.code ? reply.code : 'invalid_response')
}

export function createLayaConfigForm(iii: Engine) {
  return function BoundLayaConfigForm(props: ConfigFormProps) {
    return <LayaConfigForm {...props} iii={iii} />
  }
}

export function LayaConfigForm({ iii, ...props }: ConfigFormProps & { iii: Engine }) {
  const rootRef = useRef<HTMLDivElement>(null)
  // null = the first probe has not answered yet.
  const [loaded, setLoaded] = useState<ModelCard | null>(null)
  const [probeError, setProbeError] = useState<string | null>(null)
  const refresh = useCallback(() => {
    setProbeError(null)
    loadedModel(iii)
      .then(setLoaded)
      .catch((error: unknown) => setProbeError(error instanceof Error ? error.message : String(error)))
  }, [iii])
  useEffect(() => {
    refresh()
  }, [refresh])

  const focusField = props.focusField?.[0]
  useEffect(() => {
    if (!focusField || !knownFields.includes(focusField)) return
    const control = rootRef.current?.querySelector<HTMLElement>(`#laya-cfg-${focusField}`)
    control?.scrollIntoView?.({ block: 'center' })
    control?.focus()
  }, [focusField])

  if (props.value !== null && (typeof props.value !== 'object' || Array.isArray(props.value))) {
    return (
      <StatusPanel
        variant="info"
        headline="This setting is stored as a single value"
        detail="Edit it in the configuration source."
      />
    )
  }
  // The worker refuses a stored `revision` (removed setting), so no edit carries it forward.
  const { revision: _removed, ...value } = props.value ?? {}
  const setString = (field: string, raw: string | undefined) => {
    const next = { ...value }
    if (raw === undefined || raw === '') delete next[field]
    else next[field] = raw
    props.onChange(next)
  }
  const setNumber = (field: string, raw: string, allowZero = false) => {
    const next = { ...value }
    if (raw === '') delete next[field]
    else {
      const number = Number(raw)
      if (!Number.isSafeInteger(number) || number < (allowZero ? 0 : 1)) return
      next[field] = number
    }
    props.onChange(next)
  }
  // An absent flag takes the worker's default, so only a value that differs is stored.
  const setBool = (field: string, on: boolean, fallback: boolean) => {
    const next = { ...value }
    if (on === fallback) delete next[field]
    else next[field] = on
    props.onChange(next)
  }
  const preload = Array.isArray(value.preload) ? value.preload.filter((entry): entry is string => typeof entry === 'string') : []
  const setPreload = (model: string, on: boolean) => {
    const next = { ...value }
    const list = preload.filter((entry) => entry !== model)
    if (on) list.push(model)
    if (list.length === 0) delete next.preload
    else next.preload = list
    props.onChange(next)
  }
  const unassociatedErrors = [...(props.errors?.entries() ?? [])].filter(
    ([pointer]) => !knownFields.some((field) => pointer === `/${field}`),
  )
  const selectedModel = typeof value.model === 'string' ? value.model : DEFAULT_MODEL
  const status =
    loaded === null && !probeError ? (
      <Chip tone="neutral">Checking the worker</Chip>
    ) : probeError ? (
      <Chip tone="warning">Worker not answering · {probeError}</Chip>
    ) : loaded && loaded.name !== selectedModel ? (
      <Chip tone="warning">Running {loaded.name} · restart to load {selectedModel}</Chip>
    ) : (
      // The release date is the checkpoint's git revision: its short form says enough.
      <Chip tone="success">
        Running {loaded?.name} · {loaded?.release_date?.slice(0, 7)}
      </Chip>
    )

  return (
    <div className="laya-ui-form" ref={rootRef}>
      <SettingsSection
        title="Checkpoint"
        description="Runs on this machine with no API key. Downloads when it starts."
      >
        <SettingsList>
          <SettingsField
            id="laya-cfg-model"
            field="model"
            label="Model"
            description="Restart needed."
            error={props.errors?.get('/model')}
            meta={status}
            renderControl={(controlProps) => (
              <Select
                {...controlProps}
                value={typeof value.model === 'string' ? value.model : undefined}
                options={MODELS}
                placeholder={DEFAULT_MODEL}
                allowEmpty
                emptyLabel={`Built-in default (${DEFAULT_MODEL})`}
                onClear={() => setString('model', undefined)}
                onChange={(next) => setString('model', next)}
                aria-label="Model"
              />
            )}
          />
          <SettingsField
            id="laya-cfg-threads"
            field="threads"
            label="CPU threads"
            description="Best near your performance-core count. Restart needed."
            error={props.errors?.get('/threads')}
            renderControl={(controlProps) => (
              <Input
                {...controlProps}
                type="number"
                min={1}
                step={1}
                aria-label="CPU threads"
                placeholder="8"
                value={typeof value.threads === 'number' ? String(value.threads) : ''}
                onChange={(next) => setNumber('threads', next)}
              />
            )}
          />
          <SettingsField
            id="laya-cfg-gpu_layers"
            field="gpu_layers"
            label="GPU layers"
            description="Empty runs every layer on the GPU, 0 runs none. Restart needed."
            error={props.errors?.get('/gpu_layers')}
            renderControl={(controlProps) => (
              <Input
                {...controlProps}
                type="number"
                min={0}
                step={1}
                aria-label="GPU layers"
                placeholder="all"
                value={typeof value.gpu_layers === 'number' ? String(value.gpu_layers) : ''}
                onChange={(next) => setNumber('gpu_layers', next, true)}
              />
            )}
          />
        </SettingsList>
      </SettingsSection>
      <SettingsSection
        title="Routing"
        description="Each extra checkpoint uses about 1 GB of memory."
      >
        <SettingsList>
          <SettingsField
            id="laya-cfg-preload"
            field="preload"
            label="Preload checkpoints"
            description="Loaded at start for routing. Restart needed."
            error={props.errors?.get('/preload')}
            renderControl={(controlProps) => (
              <div id={controlProps.id} aria-describedby={controlProps['aria-describedby']}>
                {MODELS.filter(({ value: model }) => model !== selectedModel).map(({ value: model, description }) => (
                  <Checkbox
                    key={model}
                    name={`preload:${model}`}
                    label={`${model} · ${description}`}
                    checked={preload.includes(model)}
                    onChange={(event) => setPreload(model, event.currentTarget.checked)}
                  />
                ))}
              </div>
            )}
          />
          {routingFlags.map(({ field, fallback, label, description }) => (
            <SettingsField
              key={field}
              id={`laya-cfg-${field}`}
              field={field}
              label={label}
              description={description}
              error={props.errors?.get(`/${field}`)}
              renderControl={(controlProps) => (
                <Checkbox
                  {...controlProps}
                  aria-label={label}
                  checked={typeof value[field] === 'boolean' ? value[field] : fallback}
                  onChange={(event) => setBool(field, event.currentTarget.checked, fallback)}
                />
              )}
            />
          ))}
        </SettingsList>
      </SettingsSection>
      <SettingsSection
        title="Execution limits"
        description="Apply to new calls right away."
      >
        <SettingsList>
          {limitFields.map(({ field, label, fallback, description }) => (
            <SettingsField
              key={field}
              id={`laya-cfg-${field}`}
              field={field}
              label={label}
              description={description}
              error={props.errors?.get(`/${field}`)}
              renderControl={(controlProps) => (
                <Input
                  {...controlProps}
                  type="number"
                  min={1}
                  step={1}
                  aria-label={label}
                  placeholder={String(fallback)}
                  value={typeof value[field] === 'number' ? String(value[field]) : ''}
                  onChange={(next) => setNumber(field, next)}
                />
              )}
            />
          ))}
        </SettingsList>
      </SettingsSection>
      {unassociatedErrors.length > 0 ? (
        <StatusPanel
          variant="alert"
          headline="Review the configuration errors"
          detail={unassociatedErrors.map(([pointer, message]) => (
            <div key={pointer}>
              {pointer ? `${pointer}: ` : ''}
              {message}
            </div>
          ))}
        />
      ) : null}
    </div>
  )
}
