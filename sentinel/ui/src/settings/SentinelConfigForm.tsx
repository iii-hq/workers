import {
  Button,
  Chip,
  DirectoryPicker,
  Input,
  ModelPicker,
  SettingsDeck,
  SettingsField,
  SettingsList,
  SettingsRow,
  SettingsSection,
  Select,
  StatusPanel,
  Switch,
} from '@iii-dev/console-ui'
import type { ConfigFormProps, Host } from '@iii-dev/console-ui'
import { Folder, Trash2 } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { client } from '../api'
import { catalogKey, splitKey, withStoredModel } from './catalog.js'
import {
  addRepository,
  normalize,
  problems,
  repositoryAt,
  setPath,
  setRepositoryPath,
  setRepositoryWorkers,
} from './form-model.js'
import { WorkerTokens } from './WorkerTokens'
import type { WorkerSuggestion } from './WorkerTokens'
import { useModelCatalog } from './useModelCatalog'

/** Worker names shown on a repository row before the rest fold into a count. */
const SHOWN_WORKERS = 8
const WEEK_MS = 7 * 24 * 3_600_000

/**
 * What the form knows from the worker itself: the workers that failed this
 * week (the names worth suggesting, and the unmapped ones worth pointing
 * out) and which mapped checkouts are actually on disk. Read once per form
 * mount; it is advice, so a failed read shows nothing rather than an error.
 */
function useWorkerFacts(host: Host) {
  const [seen, setSeen] = useState<string[]>([])
  const [onDisk, setOnDisk] = useState<Record<string, boolean>>({})
  useEffect(() => {
    let live = true
    const api = client(host.iii)
    api
      .groups({
        status: ['new', 'investigating', 'diagnosed', 'regressed', 'resolved', 'ignored'],
        since_ms: Date.now() - WEEK_MS,
        limit: 200,
      })
      .then((response) => live && setSeen([...new Set(response.groups.map((group) => group.service_name))].sort()))
      .catch(() => live && setSeen([]))
    api
      .status()
      .then(
        (status) =>
          live &&
          setOnDisk(Object.fromEntries(status.repositories.map((repository) => [repository.id, repository.exists]))),
      )
      .catch(() => live && setOnDisk({}))
    return () => {
      live = false
    }
  }, [host])
  return { seen, onDisk }
}

const JUDGE_PROVIDER = /^judge-([a-z0-9-]{1,64})::evaluate$/

/**
 * The `judge-<provider>` workers registered now. Their functions are
 * internal, so only a listing that includes those shows them. Nothing asks a
 * provider for its models: a local one would start loading its weights just
 * because the form opened.
 */
function useJudgeProviders(host: Host) {
  const [providers, setProviders] = useState<string[]>([])
  useEffect(() => {
    let live = true
    host.iii
      .call<{ functions?: { function_id: string }[] }>(
        'engine::functions::list',
        { include_internal: true },
        { timeoutMs: 10_000 },
      )
      .then((reply) => {
        if (!live) return
        const names = (reply?.functions ?? []).flatMap((fn) => JUDGE_PROVIDER.exec(fn.function_id)?.[1] ?? [])
        setProviders([...new Set(names)].sort())
      })
      .catch(() => live && setProviders([]))
    return () => {
      live = false
    }
  }, [host])
  return providers
}

/**
 * The worker's own settings form.
 *
 * Two things it deliberately does not offer: the ingest budgets — a breaker
 * threshold is not a decision an operator should have to make — and anything
 * about the decision tier, which this version does not have. Keys it does
 * not render are carried through untouched on every save.
 */
export function SentinelConfigForm({
  focusField,
  host,
  value,
  onChange,
}: ConfigFormProps & { host: Host }) {
  const config = normalize(value)
  const { catalog, loading } = useModelCatalog(host)
  const [openRepository, setOpenRepository] = useState<string | null>(null)
  const issues = problems(config)
  const update = (path: string, next: unknown) =>
    onChange(setPath(config, path, next) as ConfigFormProps['value'])

  const investigation = config.investigation as { model?: string; provider?: string }
  const triage = config.triage as { enabled?: boolean; delay_ms?: number; model?: string; provider?: string }
  const judges = useJudgeProviders(host)
  // A stored provider that is not running now still shows as chosen.
  const judgeOptions = [...new Set([...judges, ...(triage.provider ? [triage.provider] : [])])].map((provider) => ({
    value: provider,
    label: provider,
  }))
  const selectedModel = catalogKey(investigation.model, investigation.provider)
  // The two fields move together: a picked row knows its provider, and a
  // cleared field must not leave a provider pointing at nothing.
  const setModel = (model: string, provider: string) =>
    onChange(
      setPath(config, 'investigation', {
        ...investigation,
        model,
        // Absent rather than empty: a blank provider is not a provider, and
        // the worker would carry the empty string into the turn.
        provider: provider || undefined,
      }) as ConfigFormProps['value'],
    )

  const repositories = Array.isArray(config.projects)
    ? (config.projects as { id: string; path: string; workers: string[] }[])
    : []
  const ignored = Array.isArray(config.ignore_services) ? (config.ignore_services as string[]) : []
  const joinSeconds =
    ((config.sources as { log?: { join_window_ms?: number } }).log?.join_window_ms ?? 2000) / 1000
  const facts = useWorkerFacts(host)
  const mapped = new Map(repositories.flatMap((repository) => repository.workers.map((worker) => [worker, repository.id])))
  const unmapped = facts.seen.filter((worker) => !mapped.has(worker))
  // What a repository can be given: the workers that failed lately, and the
  // ones another repository holds — picking one of those moves it.
  const suggestionsFor = (id: string): WorkerSuggestion[] => [
    ...unmapped.map((worker) => ({ value: worker, description: 'failed this week, no project' })),
    ...[...mapped]
      .filter(([, owner]) => owner !== id)
      .map(([worker, owner]) => ({ value: worker, description: `in ${owner}, moves here` })),
  ]
  const [folderError, setFolderError] = useState<string | null>(null)
  useEffect(() => setFolderError(null), [openRepository])
  const openAt = (directory: string) => {
    // A folder already mapped opens that repository instead of adding a copy.
    const existing = repositoryAt(config, directory)
    if (existing) {
      setOpenRepository(existing.id)
      return
    }
    const next = addRepository(config, directory)
    onChange(next as ConfigFormProps['value'])
    // Straight into the new repository: without workers it maps nothing.
    setOpenRepository(repositoryAt(next, directory)?.id ?? null)
  }
  const selected = repositories.find((repository) => repository.id === openRepository)

  // A host deep link names a field by its dotted path. Open the deck level
  // that holds it first, then focus the control and put it on screen.
  const root = useRef<HTMLDivElement | null>(null)
  const honoured = useRef<string | null>(null)
  const path = focusField?.map(String).join('.') ?? null
  useEffect(() => {
    if (!path || honoured.current === path) return
    const index = path.startsWith('projects.') ? Number(path.split('.')[1]) : Number.NaN
    if (Number.isInteger(index)) {
      const wanted = repositories[index]?.id ?? null
      if (wanted && openRepository !== wanted) {
        setOpenRepository(wanted)
        return
      }
    }
    const target = root.current?.querySelector<HTMLElement>(
      `[data-field="${CSS.escape(path)}"]`,
    )
    if (!target) return
    honoured.current = path
    target.focus()
    target.scrollIntoView({ block: 'center' })
  }, [path, openRepository])


  return (
    <div className="sentinel-ui-config" ref={root}>
      {issues.length > 0 ? (
        <StatusPanel
          variant="warn"
          headline="Fix these before saving"
          detail={issues.join(' · ')}
        />
      ) : null}

      <SettingsSection
        title="Investigation"
        description="Runs have no token or cost cap. You can stop one anytime."
      >
        <SettingsList>
          <SettingsField
            field="investigation.model"
            label="Model"
            description="Each run starts with this model. Empty means you pick each time."
            renderControl={(props) => (
              // The chat's own picker. It takes no id or label of its own, so
              // the row's label names the group and deep links focus it.
              <div
                role="group"
                aria-label="Investigation model"
                aria-describedby={props['aria-describedby']}
                data-field={props['data-field']}
                tabIndex={-1}
                className="sentinel-ui-model"
              >
                <ModelPicker
                  value={selectedModel || null}
                  options={withStoredModel(catalog, selectedModel)}
                  // The investigation config stores a model, not an effort.
                  thinkingLevel="default"
                  onThinkingLevelChange={() => {}}
                  showReasoningEffort={false}
                  showRefresh={false}
                  showProviderConfiguration={false}
                  loading={loading}
                  placeholder="Pick per run"
                  className="sentinel-ui-model-picker"
                  onChange={(next) => {
                    const { model, provider } = splitKey(next)
                    setModel(model, provider)
                  }}
                />
                {selectedModel ? (
                  <Button type="button" variant="ghost" size="sm" onClick={() => setModel('', '')}>
                    No default
                  </Button>
                ) : null}
              </div>
            )}
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        title="Projects"
        description="Where each worker's code lives on this machine."
      >
        <SettingsDeck
          open={Boolean(selected)}
          title={selected?.id ?? ''}
          description={selected?.path}
          onBack={() => setOpenRepository(null)}
          overview={
            <SettingsList>
              {repositories.length === 0 ? (
                <SettingsRow
                  label="No project mapped"
                  description="Investigations use error traces only."
                />
              ) : (
                repositories.map((repository) => (
                  <SettingsRow
                    key={repository.id}
                    label={
                      <span className="sentinel-ui-repo-label">
                        <Folder size={16} aria-hidden="true" />
                        {repository.id}
                        <span className="sentinel-ui-repo-path">{repository.path}</span>
                      </span>
                    }
                    description={
                      repository.workers.length > 0 ? (
                        <span className="sentinel-ui-repo-workers">
                          {repository.workers.slice(0, SHOWN_WORKERS).map((worker) => (
                            <Chip key={worker} className="sentinel-ui-mono">
                              {worker}
                            </Chip>
                          ))}
                          {repository.workers.length > SHOWN_WORKERS ? (
                            <Chip>+ {repository.workers.length - SHOWN_WORKERS} more</Chip>
                          ) : null}
                        </span>
                      ) : (
                        <Chip tone="warning">no workers mapped to it</Chip>
                      )
                    }
                    control={
                      <Button size="sm" variant="ghost" onClick={() => setOpenRepository(repository.id)}>
                        Edit
                      </Button>
                    }
                  />
                ))
              )}
              <SettingsRow
                label={
                  unmapped.length > 0 ? (
                    <span className="sentinel-ui-quiet">
                      Seen this week, no project:{' '}
                      <span className="sentinel-ui-mono">{unmapped.join(', ')}</span>
                    </span>
                  ) : (
                    <span className="sentinel-ui-quiet">Every worker seen this week has a project.</span>
                  )
                }
                control={
                  // No `data-settings-deck-fallback`: `DirectoryPicker` does
                  // not forward unknown props, so it would never reach the DOM.
                  <DirectoryPicker value={null} emptyLabel="Add project" onChange={openAt} />
                }
              />
            </SettingsList>
          }
          detail={
            selected ? (
              <SettingsList>
                <SettingsField
                  field={`projects.${repositories.indexOf(selected)}.path`}
                  label="Folder"
                  description="Investigations read it but never change it."
                  error={folderError}
                  renderControl={() => (
                    <DirectoryPicker
                      value={selected.path}
                      externalError={
                        facts.onDisk[selected.id] === false ? 'This folder no longer exists.' : null
                      }
                      onChange={(directory) => {
                        const other = repositoryAt(config, directory)
                        if (other && other.id !== selected.id) {
                          setFolderError(`That folder is already mapped as ${other.id}.`)
                          return
                        }
                        setFolderError(null)
                        onChange(setRepositoryPath(config, selected.id, directory) as ConfigFormProps['value'])
                      }}
                    />
                  )}
                />
                <SettingsField
                  field={`projects.${repositories.indexOf(selected)}.workers`}
                  label="Workers"
                  description="Adding one from another project moves it here."
                  layout="stacked"
                  controlSize="full"
                  renderControl={(props) => (
                    <WorkerTokens
                      control={props}
                      label={`Workers in ${selected.id}`}
                      value={selected.workers}
                      onChange={(next) =>
                        onChange(setRepositoryWorkers(config, selected.id, next) as ConfigFormProps['value'])
                      }
                      suggestions={suggestionsFor(selected.id)}
                      empty="No workers yet. Add one to use this project."
                    />
                  )}
                />
                <SettingsRow
                  label="Remove"
                  description="Recorded errors stay."
                  control={
                    <Button
                      risky={false}
                      size="sm"
                      variant="ghost"
                      onClick={() => {
                        update(
                          'projects',
                          repositories.filter((repository) => repository.id !== selected.id),
                        )
                        setOpenRepository(null)
                      }}
                    >
                      <Trash2 size={16} />
                      <span>Remove</span>
                    </Button>
                  }
                />
              </SettingsList>
            ) : null
          }
        />
      </SettingsSection>

      <SettingsSection
        title="Sources"
        description="What counts as an error."
      >
        <SettingsList>
          <SettingsRow
            label="Error spans"
            description="Failed calls in traces."
            control={
              <Switch
                aria-label="Error spans"
                checked={Boolean(
                  (config.sources as { trace?: { enabled?: boolean } }).trace?.enabled,
                )}
                onChange={(event) => update('sources.trace.enabled', event.target.checked)}
              />
            }
          />
          <SettingsRow
            label="Error logs"
            description={`Grouped with a failed call in the same trace within ${joinSeconds} s.`}
            control={
              <Switch
                aria-label="Error logs"
                checked={Boolean((config.sources as { log?: { enabled?: boolean } }).log?.enabled)}
                onChange={(event) => update('sources.log.enabled', event.target.checked)}
              />
            }
          />
          <SettingsField
            field="ignore_services"
            label="Ignored workers"
            description="Errors from these are never recorded. Sentinel is always ignored."
            layout="stacked"
            controlSize="full"
            renderControl={(props) => (
              <WorkerTokens
                control={props}
                label="Ignored workers"
                value={ignored}
                onChange={(next) => update('ignore_services', next)}
                suggestions={facts.seen.map((worker) => ({ value: worker, description: 'failed this week' }))}
                empty="None. Every worker is watched."
              />
            )}
          />
          <SettingsRow
            label="Ingest"
            description="Records new errors. Turning it off keeps what's recorded."
            control={
              <Switch
                aria-label="Ingest"
                checked={Boolean(config.enabled)}
                onChange={(event) => update('enabled', event.target.checked)}
              />
            }
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        title="Triage"
        description="Labels new errors so you see what needs attention first."
      >
        <SettingsList>
          <SettingsRow
            label="Triage groups"
            description="Labels each new group once. Labels never resolve or ignore it."
            control={
              <Switch
                aria-label="Triage groups"
                checked={Boolean(triage.enabled)}
                onChange={(event) => update('triage.enabled', event.target.checked)}
              />
            }
          />
          <SettingsField
            field="triage.delay_ms"
            label="Wait before triage (minutes)"
            description="Lets restarts settle, so their errors count as transient."
            renderControl={(props) => (
              <Input
                {...props}
                type="number"
                min={0}
                disabled={!triage.enabled}
                value={String((triage.delay_ms ?? 300_000) / 60_000)}
                onChange={(next) => update('triage.delay_ms', Math.round(Number(next) * 60_000))}
              />
            )}
          />
          <SettingsField
            field="triage.provider"
            label="Decision model"
            description="Empty uses your default decision model."
            renderControl={(props) => (
              <Select
                {...props}
                disabled={!triage.enabled}
                value={triage.provider}
                options={judgeOptions}
                placeholder="Default"
                allowEmpty
                emptyLabel="Default"
                onClear={() => update('triage.provider', undefined)}
                onChange={(next) => update('triage.provider', next)}
              />
            )}
          />
          <SettingsField
            field="triage.model"
            label="Model"
            description="Empty uses the decision model's default."
            renderControl={(props) => (
              <Input
                {...props}
                disabled={!triage.enabled}
                value={triage.model ?? ''}
                placeholder="Default"
                onChange={(next) => update('triage.model', next.trim())}
              />
            )}
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        title="Retention"
        description="Hourly counts are always kept."
      >
        <SettingsList>
          <SettingsField
            field="retention.evidence_per_group"
            label="Full evidence per group"
            description="Occurrences that keep their full trace and logs."
            renderControl={(props) => (
              <Input
                {...props}
                type="number"
                min={1}
                value={String((config.retention as { evidence_per_group?: number }).evidence_per_group ?? 5)}
                onChange={(next) => update('retention.evidence_per_group', Number(next))}
              />
            )}
          />
          <SettingsField
            field="retention.occurrences_per_group"
            label="Occurrence rows per group"
            description="The oldest go first."
            renderControl={(props) => (
              <Input
                {...props}
                type="number"
                min={1}
                value={String(
                  (config.retention as { occurrences_per_group?: number }).occurrences_per_group ?? 1000,
                )}
                onChange={(next) => update('retention.occurrences_per_group', Number(next))}
              />
            )}
          />
          <SettingsField
            field="retention.resolved_ttl_days"
            label="Archive resolved groups after (days)"
            renderControl={(props) => (
              <Input
                {...props}
                type="number"
                min={1}
                value={String((config.retention as { resolved_ttl_days?: number }).resolved_ttl_days ?? 90)}
                onChange={(next) => update('retention.resolved_ttl_days', Number(next))}
              />
            )}
          />
          <SettingsField
            field="retention.cron"
            label="Prune schedule"
            description="Six or seven field cron, UTC."
            renderControl={(props) => (
              <Input
                {...props}
                value={String((config.retention as { cron?: string }).cron ?? '')}
                onChange={(next) => update('retention.cron', next)}
              />
            )}
          />
        </SettingsList>
      </SettingsSection>
    </div>
  )
}
