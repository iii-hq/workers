import type { JsonValue } from '@iii-dev/console-ui'
import type { Choice } from './types'

/**
 * What `memory::providers` answers: where extraction and embeddings send data
 * for a draft of the settings. The worker applies the same rule to its real
 * calls, so the form shows its answer and never works the choice out itself.
 */
export type Locality = 'local' | 'remote' | 'unknown'
export type FeatureState = 'off' | 'ready' | 'blocked' | 'unavailable'
export type Feature = 'extraction' | 'embeddings'

export interface FeatureStatus {
  state: FeatureState
  provider: string
  model: string
  locality: Locality
  reason: string
  detail: string
  lastError: string
  /** Memories still wait for a vector, and why. */
  backfillError: string
  /** False until the provider answers for this embedding choice. */
  confirmed: boolean
}

export type MemoryProviders = Record<Feature, FeatureStatus>

const text = (value: unknown) => (typeof value === 'string' ? value.trim() : '')

const locality = (value: unknown): Locality => (value === 'local' || value === 'remote' ? value : 'unknown')

function featureStatus(value: unknown): FeatureStatus | null {
  if (!value || typeof value !== 'object') return null
  const row = value as Record<string, unknown>
  const state = row.state
  if (state !== 'off' && state !== 'ready' && state !== 'blocked' && state !== 'unavailable') return null
  return {
    state,
    provider: text(row.provider_name) || text(row.provider),
    model: text(row.model),
    locality: locality(row.locality),
    reason: text(row.reason),
    detail: text(row.detail),
    lastError: text(row.last_error),
    backfillError: text(row.backfill_error),
    confirmed: row.confirmed !== false,
  }
}

/** `null` when the reply is not one this form can read. */
export function memoryProvidersFrom(reply: unknown): MemoryProviders | null {
  const row = (reply ?? {}) as Record<string, unknown>
  const extraction = featureStatus(row.extraction)
  const embeddings = featureStatus(row.embeddings)
  return extraction && embeddings ? { extraction, embeddings } : null
}

/**
 * The draft as `memory::providers` takes it. A cleared model or provider is
 * sent as empty (automatic). A field holding an environment template is left
 * out, so the worker answers for the value it runs with.
 */
export function providersRequest(value: JsonValue): Record<string, JsonValue> {
  const draft = value && typeof value === 'object' && !Array.isArray(value) ? value : {}
  const request: Record<string, JsonValue> = {}
  for (const key of ['extraction_model', 'embedding_provider', 'embedding_model']) {
    const stored = text(draft[key])
    if (!stored.includes('${')) request[key] = stored
  }
  for (const key of ['local_only', 'extraction_enabled', 'embeddings_enabled']) {
    if (typeof draft[key] === 'boolean') request[key] = draft[key]
  }
  // An entry stored before local-only mode existed reads as off.
  if (draft.local_only === undefined) request.local_only = false
  return request
}

const FEATURE_FIELDS: Record<Feature, string[]> = {
  extraction: ['local_only', 'extraction_enabled', 'extraction_model'],
  embeddings: ['local_only', 'embeddings_enabled', 'embedding_provider', 'embedding_model'],
}

/**
 * What to say when a field of `feature` holds an environment template: only
 * the configuration worker can expand it, so the answer is about the saved
 * value and an edit to the template does not show.
 */
export function templateNote(feature: Feature, value: JsonValue): string {
  const draft = value && typeof value === 'object' && !Array.isArray(value) ? value : {}
  return FEATURE_FIELDS[feature].some((key) => text(draft[key]).includes('${'))
    ? 'Uses an environment variable: this is where data goes now. Save to see the effect of an edit.'
    : ''
}

const REASONS: Record<string, string> = {
  pinned: 'Chosen in these settings.',
  provider_default: "Automatic: your first available provider's default model.",
  first_listed_model: "Automatic: your first available provider's first chat model.",
  first_embedder: 'Automatic: your first provider that can embed. OpenAI goes before the others.',
  embed_only_fallback: 'Automatic: none of your providers can embed, so a built-in model does.',
}

const BLOCKED: Record<Feature, string> = {
  extraction: 'Nothing is sent, and new chats are not remembered.',
  embeddings: 'Nothing is sent. Recall still works, by matching words only.',
}

export interface FeatureView {
  badge: { label: string; variant: 'default' | 'ok' | 'warn' }
  /** Where the data goes and what it can cost, one sentence per line. */
  lines: string[]
  /** The latest failure of the calls, or what stops them. */
  problem: string
}

const named = (status: FeatureStatus) => [status.provider, status.model].filter(Boolean).join(' · ')

/** `withRemote` is the same feature with Local only off, asked for while it is blocked. */
export function featureView(feature: Feature, status: FeatureStatus, withRemote?: FeatureStatus): FeatureView {
  if (status.state === 'off') {
    return { badge: { label: 'Off', variant: 'default' }, lines: ['Nothing is sent.'], problem: '' }
  }
  if (status.state === 'blocked') {
    const lines = [BLOCKED[feature]]
    if (withRemote?.state === 'ready') {
      lines.push(
        `With Local only off, it goes to ${named(withRemote)}${withRemote.locality === 'local' ? '.' : ', which may charge for it.'}`,
      )
    }
    return { badge: { label: 'Blocked', variant: 'warn' }, lines, problem: status.detail }
  }
  if (status.state === 'unavailable') {
    return { badge: { label: 'Unavailable', variant: 'warn' }, lines: [], problem: status.detail }
  }
  const reason = REASONS[status.reason]
  const lines = [named(status), ...(reason ? [reason] : [])]
  if (!status.confirmed) lines.push('Not confirmed yet: it has not answered with these settings.')
  const problem =
    status.lastError || (status.backfillError ? `Some memories are not embedded yet. ${status.backfillError}` : '')
  if (status.locality === 'local') {
    lines.push('Runs on this machine, with no provider charge.')
    return { badge: { label: 'Local', variant: 'ok' }, lines, problem }
  }
  if (status.locality === 'remote') {
    lines.push('Leaves this machine. The provider may charge for each call.')
    return { badge: { label: 'Remote', variant: 'default' }, lines, problem }
  }
  lines.push('This provider does not say where it runs. Treat it as remote: it may charge for each call.')
  return { badge: { label: 'Unknown', variant: 'warn' }, lines, problem }
}

const PLACES: Record<Locality, string> = { local: 'local', remote: 'remote', unknown: 'location unknown' }

/** `router::embed::providers` rows as choices: only providers that can embed are listed. */
export function embeddingProviderChoices(response: unknown): readonly Choice[] {
  const rows = (response as { providers?: unknown } | null | undefined)?.providers
  if (!Array.isArray(rows)) return []
  return rows.flatMap((raw) => {
    if (!raw || typeof raw !== 'object') return []
    const row = raw as Record<string, unknown>
    const id = text(row.id)
    if (!id) return []
    const facts = [PLACES[locality(row.locality)], ...(row.configured === false ? ['not configured'] : [])]
    return [{ value: id, label: `${text(row.display_name) || id} (${facts.join(', ')})` }]
  })
}
