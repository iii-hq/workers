/** Purpose-built configuration for the ADE worker. */

import {
  Button,
  type ConfigFormProps,
  EmptyState,
  type Host,
  Input,
  type JsonValue,
  Select,
  type SelectOption,
  SettingsList,
  SettingsRow,
  SettingsSection,
  Skeleton,
  StatusPanel,
  Switch,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { X } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import {
  activeTraceViewId,
  addTraceView,
  asObject,
  newTraceViewId,
  onboardingAutoOpen,
  removeTraceView,
  renameTraceView,
  stringList,
  type TraceFilterKey,
  traceFilterList,
  traceViews,
  withActiveTraceView,
  withFollowTurns,
  withOnboardingAutoOpen,
  withTraceFilterList,
} from './preferences'

interface ManifestWorker {
  worker: string
  enabled: boolean
  assets: number
  /** Why this ADE doesn't load what the worker adds. */
  refused?: string
}

interface UiManifest {
  disabled: boolean
  workers?: ManifestWorker[]
  /** Set when the ADE was started to load these workers' interfaces only. */
  allowed_workers?: string[]
  allowed_workers_set_with?: string
}

interface ConfigurationEntry {
  id: string
  name?: string
  description?: string
}

interface ConfigurationList {
  configurations?: ConfigurationEntry[]
}

interface WorkerRow {
  worker: string
  title: string
  description: string
  assets: number
  refused?: string
}

const ALL_TRACES = '__all-traces__'

function disabledWorkersOf(value: JsonValue): string[] {
  return stringList(asObject(asObject(value).injectableUi).disabledWorkers)
}

function httpPortOf(value: JsonValue): string {
  const port = asObject(value).http_port
  return typeof port === 'number' || typeof port === 'string' ? String(port) : '3113'
}

/** Mirrors the worker's `data_dir` default (`ade/src/workspace_store.rs`). */
export const DEFAULT_DATA_DIR = 'data/ade'

export function dataDirOf(value: JsonValue): string {
  const dir = asObject(value).data_dir
  return typeof dir === 'string' ? dir : ''
}

function viewOptions(value: JsonValue): SelectOption[] {
  const views = traceViews(value)
  const active = activeTraceViewId(value)
  const options: SelectOption[] = [
    { value: ALL_TRACES, label: 'All traces' },
    ...views.map((view) => ({ value: view.id, label: view.name })),
  ]
  if (active && !views.some((view) => view.id === active)) {
    options.push({ value: active, label: `${active} (missing view)` })
  }
  return options
}

const FILTER_ROWS: ReadonlyArray<{
  key: TraceFilterKey
  label: string
  description: string
  placeholder: string
}> = [
  {
    key: 'hiddenGroups',
    label: 'Hidden span groups',
    description: 'Function groups hidden in trace detail.',
    placeholder: 'harness::send',
  },
  {
    key: 'hiddenWorkers',
    label: 'Hidden workers',
    description: 'Workers whose spans are hidden in trace detail.',
    placeholder: 'context-manager',
  },
  {
    key: 'shownGroups',
    label: 'Shown producer-hidden groups',
    description: 'Groups shown even when a worker hides them.',
    placeholder: 'worker::function',
  },
  {
    key: 'shownInternal',
    label: 'Shown internal families',
    description: 'Internal span families shown in trace detail.',
    placeholder: 'session-events',
  },
]

export function InjectableUiConfigForm(props: ConfigFormProps & { host: Host }) {
  const { host } = props
  const [workers, setWorkers] = useState<WorkerRow[] | null>(null)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [allowed, setAllowed] = useState<string | null>(null)
  const value = asObject(props.value)
  const traces = asObject(value.traces)
  const disabled = useMemo(() => disabledWorkersOf(props.value), [props.value])
  const views = traceViews(props.value)
  const active = activeTraceViewId(props.value)
  const selectedView =
    active === undefined
      ? views.some((view) => view.id === 'view-sessions')
        ? 'view-sessions'
        : ALL_TRACES
      : (active ?? ALL_TRACES)

  useEffect(() => {
    let cancelled = false
    Promise.all([
      host.iii.call<UiManifest>('ade::ui-manifest', {}),
      host.iii
        .call<ConfigurationList>('configuration::list', {})
        .catch(() => ({ configurations: [] }) as ConfigurationList),
    ])
      .then(([manifest, configs]) => {
        if (cancelled) return
        if (manifest.allowed_workers) {
          const names = manifest.allowed_workers.join(', ')
          setAllowed(
            `This ADE loads ${names ? `only what these workers add: ${names}` : 'only its own pages'}. ` +
              `That is set at its start, with ${manifest.allowed_workers_set_with}.`,
          )
        }
        const byId = new Map((configs.configurations ?? []).map((configuration) => [configuration.id, configuration]))
        setWorkers(
          (manifest.workers ?? [])
            .filter((worker) => worker.worker !== 'console')
            .map((worker) => {
              const entry = byId.get(worker.worker)
              return {
                worker: worker.worker,
                title: entry?.name || worker.worker,
                description: entry?.description ?? '',
                assets: worker.assets,
                refused: worker.refused,
              }
            }),
        )
      })
      .catch((error) => {
        if (!cancelled) {
          setLoadError(errorMessage(error))
        }
      })
    return () => {
      cancelled = true
    }
  }, [host])

  const rows = useMemo(() => {
    if (!workers) return null
    const known = new Set(workers.map((worker) => worker.worker))
    const unavailable: WorkerRow[] = disabled
      .filter((worker) => !known.has(worker) && worker !== 'console')
      .map((worker) => ({
        worker,
        title: worker,
        description: 'Not adding anything to the ADE right now.',
        assets: 0,
      }))
    return [...workers, ...unavailable].sort((a, b) => a.title.localeCompare(b.title))
  }, [workers, disabled])

  const toggleWorker = (worker: string, enabled: boolean) => {
    const next = enabled
      ? disabled.filter((candidate) => candidate !== worker)
      : [...disabled.filter((candidate) => candidate !== worker), worker]
    props.onChange({
      ...value,
      injectableUi: {
        ...asObject(value.injectableUi),
        disabledWorkers: next,
      },
    })
  }

  const rootRef = useRef<HTMLDivElement | null>(null)
  useEffect(() => {
    if (!props.focusField?.length || !rootRef.current) return
    const exact = props.focusField.join('-')
    const target =
      rootRef.current.querySelector<HTMLElement>(`[data-field="${CSS.escape(exact)}"]`) ??
      rootRef.current.querySelector<HTMLElement>(`[data-field="${CSS.escape(props.focusField[0])}"]`)
    target?.scrollIntoView({ block: 'center' })
    const focusable = target?.matches('input, button, [tabindex]')
      ? target
      : target?.querySelector<HTMLElement>('input, button, [tabindex]')
    focusable?.focus()
  }, [props.focusField])

  return (
    <div className="console-ui-form" ref={rootRef}>
      <SettingsSection title="Server">
        <SettingsList>
          <SettingsRow
            data-field="http_port"
            label="HTTP port"
            description="Port the ADE serves on. No restart needed."
            meta="Use 0 to let the operating system choose an available port."
            control={
              <Input
                id="console-http-port"
                className="console-ui-port-input"
                type="number"
                inputMode="numeric"
                min={0}
                max={65535}
                step={1}
                value={httpPortOf(props.value)}
                onChange={(next) =>
                  props.onChange({
                    ...value,
                    http_port: /^\d+$/.test(next) ? Number(next) : next,
                  })
                }
                aria-label="HTTP port"
              />
            }
          />
          <SettingsRow
            data-field="data_dir"
            label="Data directory"
            description="Where the ADE keeps your tab and pane layout."
            meta={`Relative paths resolve against the Compose project directory. Default: ${DEFAULT_DATA_DIR}. Changes apply without restarting; a new location starts from the default layout.`}
            control={
              <Input
                id="console-data-dir"
                className="console-ui-path-input"
                type="text"
                value={dataDirOf(props.value)}
                placeholder={DEFAULT_DATA_DIR}
                onChange={(next) => props.onChange({ ...value, data_dir: next })}
                aria-label="Data directory"
              />
            }
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection data-field="onboarding" title="Setup">
        <SettingsList>
          <SettingsRow
            data-field="onboarding-auto_open"
            label="Open setup on first run"
            description="Opens setup until a model is connected. Turn off for a deployed ADE."
            meta="The command palette still opens it. III_CONSOLE_ONBOARDING_AUTO_OPEN=false in the worker's environment turns it off for one environment, whatever is set here."
            control={
              <Switch
                checked={onboardingAutoOpen(props.value)}
                onChange={(event) => props.onChange(withOnboardingAutoOpen(props.value, event.currentTarget.checked))}
                aria-label="Open setup on first run"
              />
            }
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection data-field="traces" title="Traces" description="Shared by every browser on this ADE.">
        <SettingsList>
          <SettingsRow
            data-field="traces-followTurns"
            label="Follow active turns"
            description="Opens the trace of the active chat’s live turn."
            control={
              <Switch
                checked={typeof traces.followTurns === 'boolean' ? traces.followTurns : true}
                onChange={(event) => props.onChange(withFollowTurns(props.value, event.currentTarget.checked))}
                aria-label="Follow active turns"
              />
            }
          />
          <SettingsRow
            data-field="traces-activeViewId"
            label="Active saved view"
            description="Shown when Traces opens."
            control={
              <div className="console-ui-select-control">
                <Select
                  aria-label="Active saved view"
                  value={selectedView}
                  options={viewOptions(props.value)}
                  onChange={(id) => props.onChange(withActiveTraceView(props.value, id === ALL_TRACES ? null : id))}
                />
              </div>
            }
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        data-field="traces-views"
        title="Saved trace views"
        description="Rename or remove saved filters."
        action={
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={() => props.onChange(addTraceView(props.value, newTraceViewId()))}
          >
            Add view
          </Button>
        }
      >
        <SettingsList>
          {views.length === 0 ? (
            <SettingsRow label="No saved views" description="Add one here or save filters from Traces." />
          ) : (
            views.map((view) => (
              <SettingsRow
                key={view.id}
                label={
                  <Input
                    aria-label={`Name for ${view.name}`}
                    value={view.name}
                    onChange={(name) => props.onChange(renameTraceView(props.value, view.id, name))}
                  />
                }
                meta={
                  typeof view.value.groupBy === 'string' && view.value.groupBy !== 'none'
                    ? `Grouped by ${view.value.groupBy}`
                    : 'Ungrouped'
                }
                action={
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={() => props.onChange(removeTraceView(props.value, view.id))}
                    aria-label={`Remove ${view.name}`}
                  >
                    Remove
                  </Button>
                }
              />
            ))
          )}
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        data-field="traces-spanFilters"
        title="Span visibility"
        description="Which spans trace detail hides or shows."
      >
        <SettingsList>
          {FILTER_ROWS.map((row) => (
            <SettingsRow
              key={row.key}
              data-field={`traces-spanFilters-${row.key}`}
              layout="stacked"
              label={row.label}
              description={row.description}
              control={
                <StringListEditor
                  label={row.label}
                  placeholder={row.placeholder}
                  values={traceFilterList(props.value, row.key)}
                  onChange={(entries) => props.onChange(withTraceFilterList(props.value, row.key, entries))}
                />
              }
            />
          ))}
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        data-field="injectableUi"
        title="Worker interface extensions"
        description={allowed ?? 'Workers that can add pages and forms to the ADE.'}
      >
        {rows === null && loadError === null ? (
          <div className="console-ui-toggle-list" aria-hidden="true">
            <Skeleton className="console-ui-toggle-skeleton" />
            <Skeleton className="console-ui-toggle-skeleton" />
          </div>
        ) : null}
        {loadError ? (
          <StatusPanel variant="alert" role="alert" headline="Could not load the worker list" detail={loadError} />
        ) : null}
        {rows?.length === 0 ? (
          <EmptyState compact title="No worker interfaces" description="No worker is adding anything to the ADE." />
        ) : null}
        {rows && rows.length > 0 ? (
          <SettingsList>
            {rows.map((row) => {
              const refused = row.refused !== undefined && row.assets === 0
              const enabled = !refused && !disabled.includes(row.worker)
              return (
                <SettingsRow
                  key={row.worker}
                  label={row.title}
                  description={row.description || 'Adds to the ADE'}
                  meta={
                    refused
                      ? `Not loaded here: ${row.refused}`
                      : row.assets > 0
                        ? `${row.assets} asset${row.assets === 1 ? '' : 's'}`
                        : 'Not currently registered'
                  }
                  control={
                    <Switch
                      checked={enabled}
                      disabled={refused}
                      onChange={(event) => toggleWorker(row.worker, event.currentTarget.checked)}
                      aria-label={`${enabled ? 'Disable' : 'Enable'} ${row.title}`}
                    />
                  }
                />
              )
            })}
          </SettingsList>
        ) : null}
      </SettingsSection>

      <ConfigurationErrors errors={props.errors} />
    </div>
  )
}

function StringListEditor({
  label,
  placeholder,
  values,
  onChange,
}: {
  label: string
  placeholder: string
  values: string[]
  onChange(values: string[]): void
}) {
  const [draft, setDraft] = useState('')
  const addDraft = () => {
    const next = draft.trim()
    if (!next) return
    if (!values.includes(next)) onChange([...values, next])
    setDraft('')
  }

  return (
    <div className="console-ui-string-list">
      {values.length > 0 ? (
        <ul className="console-ui-string-list-values" aria-label={label}>
          {values.map((entry) => (
            <li className="console-ui-string-chip" key={entry}>
              <span>{entry}</span>
              <button
                type="button"
                onClick={() => onChange(values.filter((item) => item !== entry))}
                aria-label={`Remove ${entry} from ${label}`}
              >
                <X className="iii-ui-icon" />
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      <div className="console-ui-string-list-add">
        <Input
          value={draft}
          onChange={setDraft}
          placeholder={placeholder}
          aria-label={`Add to ${label}`}
          onKeyDown={(event) => {
            if (event.key === 'Enter') {
              event.preventDefault()
              addDraft()
            }
          }}
        />
        <Button type="button" variant="ghost" size="sm" onClick={addDraft}>
          Add
        </Button>
      </div>
    </div>
  )
}

function ConfigurationErrors({ errors }: { errors: ReadonlyMap<string, string> | undefined }) {
  if (!errors || errors.size === 0) return null
  return (
    <StatusPanel
      variant="alert"
      role="alert"
      headline={`${errors.size} configuration error${errors.size === 1 ? '' : 's'}`}
      detail={[...errors.entries()].map(([pointer, message]) => (
        <div key={pointer}>
          {pointer ? `${pointer}: ` : ''}
          {message}
        </div>
      ))}
    />
  )
}
