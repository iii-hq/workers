import type { ProviderOptionDescriptor } from '@/components/chat/model-picker/lib/types'
import { makeCatalogModelKey } from '@/lib/catalog-model-key'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'
import { parseOptionDescriptors } from '@/lib/option-descriptors'
import type {
  ModelOption,
  ReasoningEffortOption,
  SpeedOption,
} from '@/types/chat'

/** Wire shape returned by `router::models::list` over the iii bus. */
export interface CatalogModelRow {
  id: string
  provider: string
  display_name: string
  context_window?: number
  supports_thinking?: boolean
  /** Absent when the router says nothing about it — see `ModelOption`. */
  supports_vision?: boolean
  reasoning_efforts?: ReasoningEffortOption[]
  supports_thinking_off?: boolean
  speeds?: SpeedOption[]
  option_descriptors?: ProviderOptionDescriptor[]
  /** The provider keeps it for those who still use it; absent means current. */
  legacy?: boolean
  /** Who made it (`openai`), where the provider serves several makers' models. */
  maker?: string
}

/** `speeds` rows other than `standard` (always implied), deduplicated. */
export function parseSpeeds(value: unknown): SpeedOption[] | undefined {
  if (!Array.isArray(value)) return undefined
  const seen = new Set<string>()
  const speeds: SpeedOption[] = []
  for (const raw of value) {
    if (!raw || typeof raw !== 'object') continue
    const row = raw as Record<string, unknown>
    const speed = typeof row.speed === 'string' ? row.speed.trim() : ''
    if (!speed || speed === 'standard' || seen.has(speed)) continue
    seen.add(speed)
    const description =
      typeof row.description === 'string' && row.description.trim()
        ? row.description.trim()
        : undefined
    speeds.push({ speed, description })
  }
  return speeds.length > 0 ? speeds : undefined
}

function parseReasoningEfforts(
  value: unknown,
): ReasoningEffortOption[] | undefined {
  if (!Array.isArray(value)) return undefined
  const seen = new Set<string>()
  const efforts: ReasoningEffortOption[] = []
  for (const raw of value) {
    if (!raw || typeof raw !== 'object') continue
    const row = raw as Record<string, unknown>
    const effort = typeof row.effort === 'string' ? row.effort.trim() : ''
    if (!effort || seen.has(effort)) continue
    seen.add(effort)
    const description =
      typeof row.description === 'string' && row.description.trim()
        ? row.description.trim()
        : undefined
    efforts.push({
      effort,
      description,
      ...(row.default === true ? { default: true } : {}),
    })
  }
  return efforts.length > 0 ? efforts : undefined
}

export async function fetchModelsCatalog(): Promise<CatalogModelRow[]> {
  const client = await getIiiClient()
  const res = await client.call<{ models?: unknown }>(
    'router::models::list',
    {},
  )
  return parseModelRows(res?.models)
}

/**
 * The `models` rows of a `router::models::list` (or
 * `harness::harnesses::models`) reply. A row without an id or a provider is
 * left out. `takesOptions` is whether a send hands `model_options` on: a
 * harness from before them passes a newer worker's `option_descriptors` through
 * all the same and drops the choice without a word, so there the older fields
 * are what can be chosen.
 */
export function parseModelRows(
  rows: unknown,
  takesOptions = false,
): CatalogModelRow[] {
  if (!Array.isArray(rows)) return []
  const out: CatalogModelRow[] = []
  for (const raw of rows) {
    if (!raw || typeof raw !== 'object') continue
    const o = raw as Record<string, unknown>
    const id = typeof o.id === 'string' ? o.id : ''
    const provider = typeof o.provider === 'string' ? o.provider : ''
    const display_name =
      typeof o.display_name === 'string' ? o.display_name : id
    const context_window =
      typeof o.context_window === 'number' && o.context_window > 0
        ? o.context_window
        : undefined
    const supports_thinking =
      typeof o.supports_thinking === 'boolean' ? o.supports_thinking : undefined
    const supports_vision =
      typeof o.supports_vision === 'boolean' ? o.supports_vision : undefined
    const supports_thinking_off =
      typeof o.supports_thinking_off === 'boolean'
        ? o.supports_thinking_off
        : undefined
    const reasoning_efforts = parseReasoningEfforts(o.reasoning_efforts)
    const speeds = parseSpeeds(o.speeds)
    const option_descriptors = takesOptions
      ? parseOptionDescriptors(o.option_descriptors)
      : undefined
    if (!id || !provider) continue
    out.push({
      id,
      provider,
      display_name,
      context_window,
      supports_thinking,
      supports_vision,
      supports_thinking_off,
      reasoning_efforts,
      speeds,
      ...(option_descriptors ? { option_descriptors } : {}),
      ...(o.legacy === true ? { legacy: true } : {}),
      ...(typeof o.maker === 'string' && o.maker ? { maker: o.maker } : {}),
    })
  }
  return out
}

/**
 * Catalog keys in the order `router::models::list` returned them. The router
 * keeps each provider's own order (claude-code lists Sonnet 5.5 first), a
 * better starting model than the alphabetically first one.
 */
export function catalogKeysInRouterOrder(
  rows: readonly CatalogModelRow[],
): string[] {
  return rows.map((row) => makeCatalogModelKey(row.provider, row.id))
}

const MODEL_VERSION = /\d+(?:\.\d+)*/

/**
 * Picker order: families (the name before its first version number)
 * alphabetically, newest version first inside a family, so `Gemini 4 Neon`
 * leads `Gemini 3.8 Flash` and `GPT-6.1` leads `GPT-6`. A name with no
 * version (`Gemini Flash Latest`) is its own family and sorts after the
 * versioned ones sharing its first words.
 */
export function compareModelNames(a: string, b: string): number {
  const va = MODEL_VERSION.exec(a)
  const vb = MODEL_VERSION.exec(b)
  const family = (name: string, v: RegExpExecArray | null) =>
    (v ? name.slice(0, v.index) : name).toLowerCase()
  const byFamily = family(a, va).localeCompare(family(b, vb))
  if (byFamily !== 0 || !va || !vb) return byFamily || a.localeCompare(b)
  const pa = va[0].split('.').map(Number)
  const pb = vb[0].split('.').map(Number)
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const newerFirst = (pb[i] ?? 0) - (pa[i] ?? 0)
    if (newerFirst !== 0) return newerFirst
  }
  return a.localeCompare(b)
}

export function catalogRowsToModelOptions(
  rows: CatalogModelRow[],
): ModelOption[] {
  const sorted = [...rows].sort((a, b) =>
    compareModelNames(a.display_name, b.display_name),
  )
  return sorted.map((m) => ({
    id: makeCatalogModelKey(m.provider, m.id),
    label: m.display_name.toLowerCase(),
    contextWindow: m.context_window,
    supportsThinking: m.supports_thinking === true,
    // Kept tri-state, unlike `supportsThinking`: "the router did not say" has
    // to stay distinguishable from "no", or every model on an older catalog
    // would refuse images.
    supportsVision: m.supports_vision,
    // Tri-state too: Off is offered, disabled, or hidden on true/unknown/false.
    supportsThinkingOff: m.supports_thinking_off,
    reasoningEfforts: m.reasoning_efforts,
    speeds: m.speeds,
    ...(m.option_descriptors
      ? { optionDescriptors: m.option_descriptors }
      : {}),
    ...(m.legacy ? { older: true } : {}),
    ...(m.maker ? { maker: m.maker } : {}),
  }))
}

/**
 * Ask each provider to re-pull its upstream model list into the catalog via
 * `provider::<id>::refresh_models`. Best-effort and parallel — a provider
 * that's offline or has no credential simply registers nothing. Callers
 * re-read `router::models::list` afterwards to pick up the refreshed catalog.
 */
export async function refreshProviderModels(
  providers: readonly string[],
): Promise<void> {
  const client = await getIiiClient()
  await Promise.allSettled(
    providers.map((p) =>
      client.call(`provider::${p}::refresh_models`, {}).catch(() => undefined),
    ),
  )
}

/** Explicit retry keeps transport failures observable; diagnostics come from the router. */
export async function retryXaiModels(): Promise<void> {
  const client = await getIiiClient()
  await client.call('provider::xai::refresh_models', {})
}

/** iii:: prefix → engine-internal → delivery spans stay out of the Traces view. */
const MODELS_CHANGED_FN = 'iii::console::models_changed'
/** llm-router's catalog event function (called on every reconcile). */
const ON_MODELS_CHANGED_FN = 'router::models::on-changed'
const PROVIDERS_CHANGED_FN = 'iii::console::providers_changed'
/** Called on provider availability flips (worker registered / dispatch found it gone). */
const ON_PROVIDER_CHANGED_FN = 'router::provider::on-changed'

async function observeRouter(
  fnId: string,
  functionId: string,
  onChange: (payload: unknown) => void,
): Promise<() => void> {
  const client = await getIiiClient()
  let offHandler: (() => void) | undefined
  let offObserver: (() => void) | undefined
  try {
    // `on()` registers `<fn>::<browserId>`; the observer targets the same id.
    offHandler = client.on(fnId, (payload) => {
      onChange(payload)
    })
    offObserver = client.observe(functionId, `${fnId}::${client.browserId}`)
  } catch {
    offObserver?.()
    offHandler?.()
    return () => {}
  }
  let disposed = false
  return () => {
    if (disposed) return
    disposed = true
    offHandler?.()
    try {
      offObserver?.()
    } catch {
      // SDK already disposed; nothing to do.
    }
  }
}

/**
 * Observe llm-router's `router::models::on-changed` so the picker re-pulls
 * the catalog when a provider reconciles — credential added/removed,
 * `refresh_models`, or a provider worker added/removed.
 *
 * Registers a browser-local handler and observes the router's function with
 * it (`llm-router/README.md` § Events). Returns a disposer. While
 * llm-router is absent the observer stays pending, and callers rely on
 * manual refresh / config-save hooks.
 */
export async function subscribeModelChanges(
  onChange: () => void,
): Promise<() => void> {
  return observeRouter(MODELS_CHANGED_FN, ON_MODELS_CHANGED_FN, () =>
    onChange(),
  )
}

export interface ProviderChangedEvent {
  provider: string
  op: string
}

/**
 * Observe `router::provider::on-changed` — availability flips (a provider
 * worker (re)registered, or a dispatch discovered it gone). Model catalogs
 * survive a provider going down, so this event updates the existing
 * provider snapshot and greys/un-greys the group without another list request.
 */
export async function subscribeProviderChanges(
  onChange: (event: ProviderChangedEvent) => void,
): Promise<() => void> {
  return observeRouter(
    PROVIDERS_CHANGED_FN,
    ON_PROVIDER_CHANGED_FN,
    (payload) => {
      if (!payload || typeof payload !== 'object') return
      const row = payload as Record<string, unknown>
      if (typeof row.provider !== 'string' || typeof row.op !== 'string') return
      onChange({ provider: row.provider, op: row.op })
    },
  )
}

/** A harness's model list: the picker's groups and their models (chat harnesses D15). */
export const HARNESS_MODELS_FN = 'harness::harnesses::models'
/** Says when a harness's model list changed; filtered on `input.harness`. */
export const HARNESS_MODELS_CHANGED_FN = 'harness::harnesses::on-models-changed'

export interface HarnessModelList {
  providers: ProviderListEntry[]
  rows: CatalogModelRow[]
}

/**
 * A harness's model list, in `llm-router`'s shape: iii's is the router's,
 * row for row, so the picker reads it as it read the router. The provider
 * rows are remembered for iii (the turn-failure card's provider text).
 */
export async function fetchHarnessModels(
  harness: string,
  timeoutMs?: number,
): Promise<HarnessModelList> {
  const client = await getIiiClient()
  const res = await client.call<{
    providers?: unknown
    models?: unknown
    /** The harness takes `options.model_options` on a send. */
    model_options?: unknown
  }>(
    HARNESS_MODELS_FN,
    { harness },
    ...(timeoutMs === undefined ? [] : ([{ timeoutMs }] as const)),
  )
  const providers = parseProviderList(res?.providers)
  if (harness === 'iii') rememberProviderList(providers)
  return {
    providers,
    rows: parseModelRows(res?.models, res?.model_options === true),
  }
}

/**
 * Observe `harness::harnesses::on-models-changed` for one harness: iii's
 * forwards llm-router's model and provider changes. Returns a disposer; a
 * client that cannot observe gets a no-op one (the picker's refresh button
 * and the config-save hook still re-read).
 */
export async function subscribeHarnessModelChanges(
  harness: string,
  onChange: (provider: string | undefined) => void,
): Promise<() => void> {
  try {
    return await subscribeObserved<unknown>(
      HARNESS_MODELS_CHANGED_FN,
      { filters: { 'input.harness': { $eq: harness } } },
      (payload) => {
        const provider =
          payload && typeof payload === 'object'
            ? (payload as Record<string, unknown>).provider
            : undefined
        onChange(typeof provider === 'string' ? provider : undefined)
      },
      { handler: 'iii::console::harness_models_changed' },
    )
  } catch {
    return () => {}
  }
}

/**
 * The catalog key a new chat should start on when the person has picked
 * nothing yet: the declared default of the first (by id) available provider
 * that has one, whose default is in `catalogKeys`, and that is configured.
 * A provider that owns its authentication (no `credential_env_var`: OAuth,
 * companion apps) reports `configured: false` to the router even when it is
 * signed in, so for those a default that reached the catalog is proof enough,
 * the same rule the picker uses to call its catalog usable.
 * `null` when no provider qualifies; callers fall back to the router's first
 * model.
 */
export function preferredStartingModel(
  providers: readonly ProviderListEntry[],
  catalogKeys: ReadonlySet<string>,
): string | null {
  const ranked = [...providers].sort((a, b) => a.id.localeCompare(b.id))
  for (const p of ranked) {
    if (!p.default_model || !p.available || discoveryBlocksModels(p)) continue
    if (p.configured === false && p.credential_env_var !== undefined) continue
    const key = makeCatalogModelKey(p.id, p.default_model)
    if (catalogKeys.has(key)) return key
  }
  return null
}

export type DiscoveryOutcome =
  | 'success'
  | 'empty'
  | 'not_configured'
  | 'billing'
  | 'authentication'
  | 'permission'
  | 'rate_limit'
  | 'unavailable'
  | 'invalid_response'
export interface DiscoveryStatus {
  outcome: DiscoveryOutcome
  http_status?: number
  code?: string
  stale: boolean
  checked_at_ms: number
}
const DISCOVERY_OUTCOMES = new Set([
  'success',
  'empty',
  'not_configured',
  'billing',
  'authentication',
  'permission',
  'rate_limit',
  'unavailable',
  'invalid_response',
])
const DISCOVERY_CODES = new Set([
  'permission-denied',
  'invalid-api-key',
  'insufficient-credits',
  'spending-limit-exceeded',
  'rate-limit-exceeded',
])
function parseDiscovery(value: unknown): DiscoveryStatus | undefined {
  if (!value || typeof value !== 'object') return undefined
  const row = value as Record<string, unknown>
  if (typeof row.outcome !== 'string' || !DISCOVERY_OUTCOMES.has(row.outcome))
    return undefined
  return {
    outcome: row.outcome as DiscoveryOutcome,
    http_status:
      typeof row.http_status === 'number' &&
      Number.isInteger(row.http_status) &&
      row.http_status >= 100 &&
      row.http_status <= 599
        ? row.http_status
        : undefined,
    code:
      typeof row.code === 'string' && DISCOVERY_CODES.has(row.code)
        ? row.code
        : undefined,
    stale: row.stale === true,
    checked_at_ms:
      typeof row.checked_at_ms === 'number' ? row.checked_at_ms : 0,
  }
}
export function discoveryBlocksModels(
  provider: ProviderListEntry | undefined,
): boolean {
  return (
    provider?.id === 'xai' &&
    ['billing', 'authentication', 'permission', 'not_configured'].includes(
      provider.discovery?.outcome ?? '',
    )
  )
}

/** A provider declared to the router, from `router::provider::list`. */
export interface ProviderListEntry {
  discovery?: DiscoveryStatus
  id: string
  display_name: string
  supports_model_listing: boolean
  /** API-key env var declared by the provider; absent for provider-owned auth. */
  credential_env_var?: string
  /** Whether the router currently has the credentials/settings it needs. */
  configured?: boolean
  /**
   * The provider WORKER is loaded/connected. `false` = the router knows the
   * provider (its models may still sit in the catalog) but dispatching to it
   * fails with `router/provider_unavailable` — the picker renders the group
   * as "not loaded" and disables its models.
   */
  available: boolean
  /**
   * Inline SVG mark the provider worker declared (`icon_svg`), painted as a
   * mask for a provider the console has no logo for (`lib/logos`). Absent on
   * providers that ship no mark and on older routers.
   */
  icon_svg?: string
  /**
   * Where the router's credential came from: `config` (a literal in the
   * router configuration), `env` (its environment), `secret` (a
   * `secret://` reference resolved through the secrets worker) or `none`.
   * Absent on routers older than secret references.
   */
  credential_source?: 'config' | 'env' | 'secret' | 'none'
  /** The `secret://NAME` the provider's slice points at, when it does. */
  credential_ref?: string
  /** Why the credential did not resolve, in the router's words. */
  credential_error?: string
  /**
   * The model the provider recommends starting on, already checked by the
   * router against its live catalog. Absent when the provider declares none,
   * nothing in its family is listed, or the router predates defaults.
   */
  default_model?: string
  /** The thinking level the provider pairs with it; absent means omit. */
  default_thinking_level?: string
  /**
   * Guidance the provider declared for a context-overflow failure on one of
   * its models (`context_overflow_hint`): the failure card shows it under the
   * generic steps. Absent on providers that declared none and on older
   * routers.
   */
  context_overflow_hint?: string
}

let lastProviderList: ReadonlyMap<string, ProviderListEntry> = new Map()

/**
 * Keep the latest provider list where message-level UI can reach it without
 * a fetch (the turn-failure card looks up provider-declared text by id).
 * `fetchProviderList` calls this on every successful read.
 */
export function rememberProviderList(entries: ProviderListEntry[]): void {
  lastProviderList = new Map(entries.map((entry) => [entry.id, entry]))
}

export function rememberedProvider(id: string): ProviderListEntry | undefined {
  return lastProviderList.get(id)
}

const CREDENTIAL_SOURCES = new Set(['config', 'env', 'secret', 'none'])

/**
 * List providers present as worker processes (regardless of whether they have
 * a credential). Used so the picker can surface a present-but-unconfigured
 * provider with a gear that opens its configuration.
 */
export async function fetchProviderList(): Promise<ProviderListEntry[]> {
  const client = await getIiiClient()
  const res = await client.call<{ providers?: unknown }>(
    'router::provider::list',
    {},
  )
  const out = parseProviderList(res?.providers)
  rememberProviderList(out)
  return out
}

/** The `providers` rows of a `router::provider::list` reply, tolerant of older routers. */
export function parseProviderList(rows: unknown): ProviderListEntry[] {
  if (!Array.isArray(rows)) return []
  const out: ProviderListEntry[] = []
  for (const raw of rows) {
    if (!raw || typeof raw !== 'object') continue
    const o = raw as Record<string, unknown>
    const id = typeof o.id === 'string' ? o.id : ''
    if (!id) continue
    out.push({
      id,
      discovery: parseDiscovery(o.discovery),
      display_name: typeof o.display_name === 'string' ? o.display_name : id,
      supports_model_listing: o.supports_model_listing === true,
      credential_env_var:
        typeof o.credential_env_var === 'string'
          ? o.credential_env_var
          : undefined,
      // Absent on older routers; picker consumers fall back to catalog rows.
      configured: typeof o.configured === 'boolean' ? o.configured : undefined,
      // Absent on older routers — treat as available (previous behavior).
      available: o.available !== false,
      icon_svg:
        typeof o.icon_svg === 'string' && o.icon_svg.trim()
          ? o.icon_svg
          : undefined,
      credential_source:
        typeof o.credential_source === 'string' &&
        CREDENTIAL_SOURCES.has(o.credential_source)
          ? (o.credential_source as ProviderListEntry['credential_source'])
          : undefined,
      credential_ref:
        typeof o.credential_ref === 'string' && o.credential_ref
          ? o.credential_ref
          : undefined,
      credential_error:
        typeof o.credential_error === 'string' && o.credential_error
          ? o.credential_error
          : undefined,
      default_model:
        typeof o.default_model === 'string' && o.default_model
          ? o.default_model
          : undefined,
      default_thinking_level:
        typeof o.default_thinking_level === 'string' && o.default_thinking_level
          ? o.default_thinking_level
          : undefined,
      context_overflow_hint:
        typeof o.context_overflow_hint === 'string' &&
        o.context_overflow_hint.trim()
          ? o.context_overflow_hint.trim()
          : undefined,
    })
  }
  return out
}
