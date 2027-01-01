// Pure logic behind the monitor settings form: the model catalog view, the
// draft, what counts as a change, and the copy that depends on data. No React.
import { formatBytes, formatDuration } from '@iii-dev/console-ui/format'
import type {
  AnalysisCostStats,
  AnalysisRecord,
  CatalogModel,
  ModelPricing,
  MonitorConfig,
  MonitorCost,
  MonitorLimits,
  MonitorModel,
  ThinkingLevel,
  TriageAvailability,
} from '../../types'
import { formatCostShort, count as grouped, investigationCaps, plural } from './detail/present'
import { clock } from './time'

/** The levels `harness::send` has a word for in `thinking_level`; any other goes to the model's provider alone. */
const SHARED_LABEL: Record<string, string> = {
  minimal: 'Minimal',
  low: 'Low',
  medium: 'Medium',
  high: 'High',
  xhigh: 'Extra high',
}

/** A level as people read it: the model's own label, else the shared one, else the word. */
export function levelLabel(level: ThinkingLevel, entry?: ModelEntry): string {
  return entry?.levels.find((own) => own.value === level)?.label ?? SHARED_LABEL[level] ?? level
}

/** The level a model is set to, wherever it is written. */
export function levelOf(model: MonitorModel): ThinkingLevel | null {
  const own = (model.provider_options?.[model.provider] as { reasoning_effort?: unknown } | undefined)?.reasoning_effort
  return typeof own === 'string' && own ? own : (model.thinking_level ?? null)
}

/** The `Select` value that means "send no thinking level". */
export const PROVIDER_DEFAULT = 'default'

export const JUDGE = 'judge-typesafe'

export interface ModelEntry {
  key: string
  model: string
  provider: string
  supportsThinking: boolean
  /** The model's thinking levels, in its order. */
  levels: Array<{ value: ThinkingLevel; label?: string }>
  displayName?: string
  contextWindow?: number
  pricing?: ModelPricing
  /** False for the saved model when the catalog does not list it (or is down). */
  listed: boolean
}

export interface CatalogOption {
  value: string
  label: string
  description?: string
  keywords: string[]
}

export interface CatalogView {
  groups: Array<{ label: string; options: CatalogOption[] }>
  byKey: Map<string, ModelEntry>
}

/** One unambiguous string per provider + model, for `Selector.value`. */
export function modelKey(provider: string, model: string): string {
  return JSON.stringify([provider, model])
}

export function modelLabel(entry: { model: string; provider: string }): string {
  return `${entry.model} · ${entry.provider}`
}

/** `claude-sonnet-5-5 · medium`: how notices name the model an analysis uses. */
export function modelWithLevel(model: MonitorModel): string {
  const level = levelOf(model)
  return level ? `${model.model} · ${level}` : model.model
}

/** The levels the catalog lists for a model; the shared ones where an older router only says that it thinks. */
function levelsOf(model: CatalogModel): ModelEntry['levels'] {
  if (model.option_descriptors) {
    const effort = model.option_descriptors.find((option) => option.role === 'reasoning')
    return (effort?.options ?? [])
      .filter((option) => option.id !== PROVIDER_DEFAULT && option.id !== 'off')
      .map((option) => ({ value: option.id, label: option.label }))
  }
  if (model.supports_thinking !== true) return []
  return Object.keys(SHARED_LABEL)
    .filter((level) => level !== 'xhigh' || model.supports_xhigh === true)
    .map((value) => ({ value }))
}

/**
 * The catalog grouped by provider. The saved model is always present, taken
 * from the saved config: the catalog never decides what is saved.
 */
export function buildCatalog(models: readonly CatalogModel[], saved: MonitorModel | null): CatalogView {
  const byKey = new Map<string, ModelEntry>()
  for (const model of models) {
    const key = modelKey(model.provider, model.id)
    if (byKey.has(key)) continue
    byKey.set(key, {
      key,
      model: model.id,
      provider: model.provider,
      supportsThinking: model.supports_thinking === true,
      levels: levelsOf(model),
      displayName: model.display_name,
      contextWindow: model.context_window,
      pricing: model.pricing,
      listed: true,
    })
  }
  if (saved) {
    const key = modelKey(saved.provider, saved.model)
    const level = levelOf(saved)
    if (!byKey.has(key)) {
      byKey.set(key, {
        key,
        model: saved.model,
        provider: saved.provider,
        supportsThinking: level !== null,
        levels: level === null ? [] : [{ value: level }],
        listed: false,
      })
    }
  }

  const byProvider = new Map<string, ModelEntry[]>()
  for (const entry of byKey.values()) {
    const bucket = byProvider.get(entry.provider) ?? []
    bucket.push(entry)
    byProvider.set(entry.provider, bucket)
  }
  const groups = [...byProvider.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([label, entries]) => ({
      label,
      options: entries
        .sort((a, b) => a.model.localeCompare(b.model))
        .map((entry) => ({
          value: entry.key,
          label: modelLabel(entry),
          description: entry.listed ? priceLine(entry) : 'Saved model, not in the catalog',
          keywords: [entry.provider, entry.displayName ?? ''].filter(Boolean),
        })),
    }))
  return { groups, byKey }
}

/** `1`, `1.32`, `0.3`: at most four decimals, trailing zeros trimmed. */
function trimmed(value: number): string {
  return String(Number(value.toFixed(4)))
}

/** `$4 / $20 per Mtok`, or `Price not listed` (never `$0`) unless the catalog gives both prices. */
export function priceText(pricing: ModelPricing | undefined): string {
  return pricing?.input !== undefined && pricing.output !== undefined
    ? `$${trimmed(pricing.input)} / $${trimmed(pricing.output)} per Mtok`
    : 'Price not listed'
}

/** `200k`, `1M`: the context window as the model pickers write it. */
function contextText(tokens: number): string {
  return tokens >= 1_000_000 ? `${trimmed(Math.round(tokens / 100_000) / 10)}M` : `${Math.round(tokens / 1000)}k`
}

/** `$4 / $20 per Mtok · 1M ctx`: what a catalog model costs and how much it holds. */
export function priceLine(entry: Pick<ModelEntry, 'pricing' | 'contextWindow'>): string {
  return [priceText(entry.pricing), entry.contextWindow ? `${contextText(entry.contextWindow)} ctx` : undefined]
    .filter(Boolean)
    .join(' · ')
}

/** Under the model picker: the chosen model's price, and what a higher thinking level does to a bill. */
export function modelPriceHint(entry: ModelEntry | undefined): string | null {
  if (!entry?.listed) return null
  return `${priceLine(entry)}.${entry.supportsThinking ? ' Higher thinking levels are slower and cost more.' : ''}`
}

/** Levels the model accepts; empty means the thinking field does not apply. */
export function thinkingChoices(entry: ModelEntry | undefined): ThinkingLevel[] {
  return entry?.levels.map((level) => level.value) ?? []
}

/** The choices of the thinking field. A level that is set but not listed stays in it, or it would read as the default. */
export function thinkingOptions(
  entry: ModelEntry | undefined,
  current: ThinkingLevel | null,
): Array<{ value: string; label: string }> {
  const listed = thinkingChoices(entry)
  if (listed.length === 0) return []
  const levels = current === null || listed.includes(current) ? listed : [current, ...listed]
  return [
    { value: PROVIDER_DEFAULT, label: 'Provider default' },
    ...levels.map((level) => ({ value: level, label: levelLabel(level, entry) })),
  ]
}

export interface Draft {
  enabled: boolean
  modelKey: string | null
  thinking: ThinkingLevel | null
  /** The codebase directory as typed; empty means code access off. */
  codeDirectory: string
  /** The daily cost cap in dollars as typed; empty means no cap. */
  costCap: string
}

export function draftFromConfig(config: MonitorConfig | null): Draft {
  return {
    enabled: config?.enabled ?? false,
    modelKey: config ? modelKey(config.model.provider, config.model.model) : null,
    thinking: config ? levelOf(config.model) : null,
    codeDirectory: config?.code_repository ?? '',
    costCap: config?.daily_cost_cap_usd === undefined ? '' : String(config.daily_cost_cap_usd),
  }
}

export const COST_CAP_ERROR = 'Enter an amount above 0, for example 5.00. Leave it empty for no cap.'

/** The typed cap: empty is no cap, a positive amount is the cap, anything else is refused. */
export function parseCostCap(text: string): { cap?: number; error?: string } {
  const typed = text.trim().replace(/^\$\s*/, '')
  if (typed === '') return {}
  const cap = /^(\d+\.?\d*|\.\d+)$/.test(typed) ? Number(typed) : Number.NaN
  return Number.isFinite(cap) && cap > 0 ? { cap } : { error: COST_CAP_ERROR }
}

/** The cap `eval::configure` gets: absent removes it. */
export function dailyCostCap(draft: Draft): number | undefined {
  return parseCostCap(draft.costCap).cap
}

export function isDirty(base: Draft, draft: Draft): boolean {
  return (
    base.enabled !== draft.enabled ||
    base.modelKey !== draft.modelKey ||
    base.thinking !== draft.thinking ||
    base.codeDirectory.trim() !== draft.codeDirectory.trim() ||
    // An amount that cannot be read never equals the saved one.
    parseCostCap(draft.costCap).error !== undefined ||
    parseCostCap(base.costCap).cap !== parseCostCap(draft.costCap).cap
  )
}

/** The directory `eval::configure` gets: trimmed, and `undefined` (access off) when blank. */
export function codeRepository(draft: Draft): string | undefined {
  return draft.codeDirectory.trim() || undefined
}

/**
 * The backend's refusal of a directory, as the message under the field. Any
 * other failure stays a save error: it says nothing about this field.
 */
export function codeDirectoryError(message: string): string | null {
  if (message.includes('code_repository must be an absolute path')) {
    return 'Use an absolute path, for example /home/you/workspaces/workers'
  }
  const notDirectory = /code_repository (.+?) is not a directory/.exec(message)
  if (notDirectory) return `Not a directory: ${notDirectory[1]}`
  // Missing and unreadable alike: the system's own reason says which.
  const unreadable = /code_repository (.+?) is not readable(?:: (.+))?$/.exec(message)
  return unreadable ? `Can't read ${unreadable[1]}${unreadable[2] ? `: ${unreadable[2]}` : ''}` : null
}

/**
 * Under the directory field: the investigation may call any function for now, so
 * what the directory does and does not protect is said next to it.
 */
export const CODE_ACCESS_RISK =
  'For now the investigation may call any function, including ones that change files or start sessions, ' +
  'while it reads untrusted transcripts. It is told to stay read-only, but the directory does not confine absolute paths.'

/** Picking a model keeps the level only when the new model accepts it. */
export function pickModel(draft: Draft, entry: ModelEntry): Draft {
  const keep = draft.thinking !== null && thinkingChoices(entry).includes(draft.thinking)
  return { ...draft, modelKey: entry.key, thinking: keep ? draft.thinking : null }
}

/** The options without the level, which the form sets; `undefined` when nothing is left. */
function withoutLevel(options: MonitorModel['provider_options'], provider: string): MonitorModel['provider_options'] {
  const own = options?.[provider]
  if (!options || own === null || typeof own !== 'object' || !('reasoning_effort' in own)) return options ?? undefined
  const { [provider]: _own, ...others } = options
  const { reasoning_effort: _level, ...rest } = own as Record<string, unknown>
  const left = { ...others, ...(Object.keys(rest).length > 0 ? { [provider]: rest } : {}) }
  return Object.keys(left).length > 0 ? (left as MonitorModel['provider_options']) : undefined
}

/**
 * The model sent to `eval::configure`. The backend compares it with the saved
 * one and skips the catalog only when they are equal, so an unchanged model is
 * sent as it is saved. A level without a shared word goes to the provider alone.
 */
export function toMonitorModel(
  entry: ModelEntry,
  thinking: ThinkingLevel | null,
  saved: MonitorModel | null,
): MonitorModel {
  const same = saved?.provider === entry.provider && saved.model === entry.model ? saved : null
  const base = { model: entry.model, provider: entry.provider }
  if (same && levelOf(same) === thinking) {
    return {
      ...base,
      ...(same.thinking_level ? { thinking_level: same.thinking_level } : {}),
      ...(same.provider_options ? { provider_options: same.provider_options } : {}),
    }
  }
  const options = withoutLevel(same?.provider_options, entry.provider)
  if (thinking === null || thinking in SHARED_LABEL) {
    return {
      ...base,
      ...(thinking ? { thinking_level: thinking } : {}),
      ...(options ? { provider_options: options } : {}),
    }
  }
  const own = { ...(options?.[entry.provider] as object | undefined), reasoning_effort: thinking }
  return { ...base, provider_options: { ...options, [entry.provider]: own } as MonitorModel['provider_options'] }
}

export function sameModel(a: MonitorModel, b: MonitorModel): boolean {
  return a.model === b.model && a.provider === b.provider && levelOf(a) === levelOf(b)
}

/** The helper under the directory field; the caps wait until the monitor reports them. */
export function codeDirectoryHelp(limits: MonitorLimits | undefined): string {
  const caps = limits
    ? ` With it, an analysis may take up to ${plural(limits.investigation_code_max_turns, 'step')} and ${tokenCap(limits.investigation_code_max_total_tokens)} tokens.`
    : ''
  return `Absolute path on the machine that runs the monitor, normally your clone of the iii workers repository. The investigation runs in this directory like a chat with it selected and reads the current code of every worker, not only the Harness.${caps} Leave it empty to keep code access off.`
}

/** `800k` for round thousands, every other number written out (`16,384`). */
export function tokenCap(tokens: number): string {
  return tokens >= 1000 && tokens % 1000 === 0 ? `${tokens / 1000}k` : grouped(tokens)
}

/**
 * The Limits section, as the monitor reports them: `[label, value]` rows.
 * Fixed for this version of the monitor, so the form only states them. The
 * investigation caps follow the saved setting: higher with a code directory.
 */
export function limitRows(limits: MonitorLimits, codeAccess: boolean): Array<[label: string, value: string]> {
  const finished = limits.retention_max_terminal === 1 ? 'analysis' : 'analyses'
  const caps = investigationCaps(limits, codeAccess)
  return [
    ['Deadline', `${formatDuration(limits.analysis_budget_ms)} per analysis, queue included`],
    ['Concurrency', `${limits.queue_concurrency} running · ${limits.max_active_analyses} not finished`],
    ['Context to models', `${formatBytes(limits.model_context_bytes)} of JSON`],
    ['Investigation steps', `${caps.steps}`],
    [
      'Investigation tokens',
      `${tokenCap(caps.totalTokens)} total · ${tokenCap(limits.investigation_max_output_tokens)} output`,
    ],
    [
      'Retention',
      `${plural(limits.retention_days, 'day')} · ${grouped(limits.retention_max_terminal)} finished ${finished}`,
    ],
  ]
}

/**
 * True when no analysis can still be running under an older config: only then
 * "running with <model>" names the saved model truthfully. An analysis never
 * outlives its deadline (`analysis_budget_ms`); until that is known nothing is
 * settled.
 */
function settled(config: MonitorConfig, now: number, budgetMs: number | undefined): boolean {
  return budgetMs !== undefined && now - config.updated_at > budgetMs
}

function running(count: number): { subject: string; verb: string } {
  return count === 1
    ? { subject: '1 running analysis', verb: 'keeps' }
    : { subject: `${count} running analyses`, verb: 'keep' }
}

/** The line under the model fields: running analyses keep their model. */
export function runningHint(
  count: number,
  config: MonitorConfig,
  now: number,
  budgetMs: number | undefined,
): string | null {
  if (count <= 0) return null
  const one = count === 1
  const noun = `${count} ${one ? 'analysis is' : 'analyses are'} running`
  const keep = one ? 'It keeps' : 'They keep'
  const tail = 'A change here applies to new analyses only.'
  return settled(config, now, budgetMs)
    ? `${noun} with ${modelWithLevel(config.model)}. ${keep} it. ${tail}`
    : `${noun}. ${keep} the model ${one ? 'it' : 'they'} started with. ${tail}`
}

/** What a save changed and what it did not, in the order an operator asks. */
export function savedNotice(input: {
  before: MonitorConfig | null
  after: MonitorConfig
  runningCount: number
  now: number
  /** `analysis_budget_ms`, when the monitor's state has been read. */
  budgetMs: number | undefined
}): string {
  const { before, after, runningCount, now, budgetMs } = input
  // Clearing the directory is said; a monitor that never had one says nothing.
  const code = after.code_repository
    ? ` and read code in ${after.code_repository}`
    : before?.code_repository
      ? ' and have no code access'
      : ''
  const parts = [`New analyses use ${modelWithLevel(after.model)}${code}.`]
  if (before && runningCount > 0 && !sameModel(before.model, after.model)) {
    const { subject, verb } = running(runningCount)
    parts.push(
      settled(before, now, budgetMs)
        ? `${subject} ${verb} ${modelWithLevel(before.model)}.`
        : `${subject} ${verb} the model ${runningCount === 1 ? 'it' : 'they'} started with.`,
    )
  }
  if (after.daily_cost_cap_usd !== before?.daily_cost_cap_usd) {
    parts.push(
      after.daily_cost_cap_usd === undefined
        ? 'The daily cost cap is removed.'
        : `Automatic analyses pause for the day once ${formatCostShort(after.daily_cost_cap_usd)} is reported.`,
    )
  }
  parts.push(`Observation is ${after.enabled ? 'on' : 'paused'}.`)
  return parts.join(' ')
}

export function triageHint(code: string | undefined): string {
  switch (code) {
    case 'missing_key':
      return 'Add the key in judge-typesafe settings.'
    case 'provider_unavailable':
    case 'unreachable':
      return 'Start the judge and judge-typesafe workers.'
    default:
      return 'Check judge-typesafe.'
  }
}

export function triageWarning(triage: TriageAvailability): string {
  const until = triage.code === 'missing_key' ? 'Until the key is added' : 'Until triage is available'
  return `${until}, new analyses fail at triage. You can still save these settings.`
}

// The Cost section: what the monitor's own analyses have cost, from its own history. Nothing here is a forecast,
// and an analysis that reported no cost is counted apart, never as $0.

const DAY_MS = 24 * 60 * 60 * 1000

/** Completed analyses with the same model and code access needed before a figure is shown. */
export const MIN_ESTIMATE = 3

/**
 * The most one investigation can cost under the monitor's limits: its total-token cap at the model's output price,
 * the dearest rate there is. A ceiling to read before the history can say anything, never a forecast: a real run
 * reads mostly cached input. `undefined` when the catalog doesn't list the price (never `$0`).
 */
export function costCeiling(
  limits: MonitorLimits,
  codeAccess: boolean,
  pricing: ModelPricing | undefined,
): number | undefined {
  if (pricing?.output === undefined) return undefined
  return (investigationCaps(limits, codeAccess).totalTokens * pricing.output) / 1_000_000
}

/** `At most about $4.40`; the history takes over once `MIN_ESTIMATE` analyses reported a cost. */
export function ceilingLine(ceiling: number | undefined, stats: AnalysisCostStats): string | null {
  return ceiling !== undefined && stats.count < MIN_ESTIMATE ? `At most about ${formatCostShort(ceiling)}` : null
}

/** `min $0.04 · median $0.38 · max $1.27`; `null` until one completed analysis reported a cost. */
export function perAnalysisLine(stats: AnalysisCostStats): string | null {
  if (stats.min === undefined || stats.median === undefined || stats.max === undefined) return null
  return `min ${formatCostShort(stats.min)} · median ${formatCostShort(stats.median)} · max ${formatCostShort(stats.max)}`
}

export function perAnalysisHint(stats: AnalysisCostStats, retentionDays: number | undefined): string {
  return stats.count === 0
    ? 'Min, median and max appear after the first completed analysis that reports a cost. Until then Reanalyze shows no estimate.'
    : `${plural(stats.count, 'analysis', 'analyses')} with a reported cost${retentionDays === undefined ? '' : `, last ${plural(retentionDays, 'day')}`}`
}

/** `3 of 12 analyses`; `null` when every investigation reported its cost. */
export function notReportedLine(stats: AnalysisCostStats): string | null {
  return stats.unknown === 0
    ? null
    : `${stats.unknown} of ${plural(stats.count + stats.unknown, 'analysis', 'analyses')}`
}

/**
 * The investigations of the last seven days from the list: `$4.82 · 12 analyses · 3 not reported`. A list at its
 * limit may not reach back seven days: the line then says "at least".
 */
export function lastWeekLine(records: readonly AnalysisRecord[], now: number, complete: boolean): string {
  const since = now - 7 * DAY_MS
  const week = records.filter((record) => record.created_at >= since && record.analyst !== undefined)
  const costs = week.flatMap((record) => (record.usage.llm_cost_usd === undefined ? [] : [record.usage.llm_cost_usd]))
  const unknown = week.length - costs.length
  const parts = [
    costs.length > 0 ? formatCostShort(costs.reduce((sum, cost) => sum + cost, 0)) : undefined,
    plural(week.length, 'analysis', 'analyses'),
    unknown > 0 ? `${unknown} not reported` : undefined,
  ].filter(Boolean)
  return `${complete ? '' : 'at least '}${parts.join(' · ')}`
}

/** `replays $2.40 + 3 not reported`: the day's replay spend, which the cap does not count; `null` when there is none. */
export function replayLine(cost: MonitorCost): string | null {
  const known = cost.today_replay_usd > 0 ? formatCostShort(cost.today_replay_usd) : undefined
  const unknown = cost.today_replay_unknown > 0 ? `${cost.today_replay_unknown} not reported` : undefined
  return known || unknown ? `replays ${[known, unknown].filter(Boolean).join(' + ')}` : null
}

/** Under the cap field: how much of it today's reported analysis cost is, or that an empty field means no cap. */
export function capProgress(cost: MonitorCost, cap: number | undefined): string {
  if (cap === undefined) return 'Empty means no cap.'
  const replays = replayLine(cost)
  return `${formatCostShort(cost.today_capture_usd)} of ${formatCostShort(cap)} reported today.${replays ? ` Not counted: ${replays}.` : ''}`
}

/** The cap's rule. The monitor's day is a UTC day, so it says where that day ends on this machine. */
export function capHelp(since: number): string {
  return `When today's reported analysis cost reaches this amount, the monitor stops starting analyses on its own until the day ends. The day is UTC: it ends at ${clock(since + DAY_MS)} on this machine. Analyses you start by hand still run. Unknown costs aren't counted, and neither are replays.`
}
