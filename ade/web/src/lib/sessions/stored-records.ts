/**
 * Readers for transcript records and names written before 0.26, so stored
 * conversations keep rendering:
 *
 * - the harness's dispatch tool, `agent_call`, recorded as `agent_trigger`;
 * - the observer activity record, `observer_fired`, recorded as
 *   `trigger_fired` with `subscription_id`, `trigger_id`, `trigger_type` and
 *   `config` in place of `observer_id`, `function_id`, `args` and `filters`;
 * - activity entry ids, `e_obs<kind>_…`, recorded as `e_trig<kind>_…`.
 *
 * It also reads a direct call with the wrapper's arguments, which the
 * harness recorded as the model wrote it until it began recording it as the
 * `agent_call` it ran as.
 *
 * Everything here reads; nothing writes the old names.
 */

import type { FunctionCallMessage, ObserverFiredData } from '@/types/chat'

/** The harness's model-facing dispatch tool. */
export const AGENT_CALL = 'agent_call'
const STORED_AGENT_CALL = 'agent_trigger'

/** Whether a recorded function call is the harness dispatch wrapper. */
export function isAgentCall(functionId: string | undefined): boolean {
  return functionId === AGENT_CALL || functionId === STORED_AGENT_CALL
}

/** The custom type of the harness's observer activity record. */
export const OBSERVER_FIRED_CUSTOM_TYPE = 'observer_fired'
const STORED_FIRED_CUSTOM_TYPE = 'trigger_fired'

/** Whether a custom record is an observer activity record. */
export function isObserverFiredType(customType: string): boolean {
  return (
    customType === OBSERVER_FIRED_CUSTOM_TYPE ||
    customType === STORED_FIRED_CUSTOM_TYPE
  )
}

/**
 * The prefix of an observer activity entry id of `kind` (`fired`, `skip`,
 * `expired`, `stale`, `unregistered`): `e_obs<kind>_`, or `e_trig<kind>_` on
 * records written before 0.26. Returns the matched prefix, or `null`.
 */
export function activityIdPrefix(
  entryId: string,
  kind: 'fired' | 'skip' | 'expired' | 'stale' | 'unregistered',
): string | null {
  for (const prefix of [`e_obs${kind}_`, `e_trig${kind}_`]) {
    if (entryId.startsWith(prefix)) return prefix
  }
  return null
}

const recordOf = (value: unknown): Record<string, unknown> | null =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null

const stringOf = (value: unknown): string | undefined =>
  typeof value === 'string' && value.length > 0 ? value : undefined

const ENVELOPE_KEYS: ReadonlySet<string> = new Set([
  'description',
  'payload',
  'namespace',
])

/**
 * The calls the harness plans as themselves, never as a wrapper's target:
 * its own functions (`is_own_tool`) and the turn's result.
 */
const OWN_FUNCTIONS: ReadonlySet<string> = new Set([
  'harness::set-description',
  'harness::todo',
  'submit_result',
])

/** The marks of arguments the harness refuses to run (`DEGRADED_MARKERS`). */
const DEGRADED_MARKERS = ['_partial', '_raw', '_invalid'] as const

/**
 * The envelope of a direct call recorded as the model wrote it. In
 * `agent_call` exposure a model sometimes calls the target by its own name
 * with the wrapper's arguments (`coder::read-file` with `{description,
 * payload}`), and the harness runs it as it would the wrapper. The harness
 * now records such a call as `agent_call`; transcripts written before keep
 * the raw form. The arguments are an envelope when their keys are some of
 * `description`, `payload` and `namespace`, `payload` among them, and the
 * payload is an object or strict JSON text holding one object and nothing
 * else, with no `_partial`, `_raw` or `_invalid` mark: what the harness
 * dispatched (it never routed the `namespace`). The harness refused any
 * other payload, so that call shows as written. The harness's own functions,
 * `submit_result` and the wrappers are never envelopes. `null` for any other
 * call, a real function's own arguments included.
 *
 * The transcript does not say which exposure a turn ran in. In native
 * exposure a function whose own arguments are exactly `{payload}` or
 * `{description, payload}`, `payload` an object, reads as an envelope too:
 * its card puts the description in the header and shows the payload alone as
 * the input. The ADE itself always sends `agent_call`; native turns come only
 * from other callers' sends and spawns.
 */
export function directCallEnvelope(
  functionId: string,
  args: unknown,
): { description?: string; payload: Record<string, unknown> } | null {
  if (OWN_FUNCTIONS.has(functionId) || isAgentCall(functionId)) return null
  const fields = recordOf(args)
  if (!fields || Object.keys(fields).some((key) => !ENVELOPE_KEYS.has(key))) {
    return null
  }
  // No `payload` reads as none: such arguments were the target's own.
  const payload = payloadObject(fields.payload)
  if (!payload || DEGRADED_MARKERS.some((marker) => marker in payload)) {
    return null
  }
  const description =
    typeof fields.description === 'string' && fields.description.trim()
      ? fields.description.trim()
      : undefined
  return { ...(description ? { description } : {}), payload }
}

/**
 * The object a payload is, or the one its JSON text holds whole. `JSON.parse`
 * is as strict as the harness's parser: no `NaN`, hex or leading zeros, no
 * raw control characters in strings, nothing but whitespace after the
 * object.
 */
function payloadObject(payload: unknown): Record<string, unknown> | null {
  if (typeof payload !== 'string') return recordOf(payload)
  try {
    return recordOf(JSON.parse(payload))
  } catch {
    return null
  }
}

/**
 * What the harness sends for a wrapper that names its target (`plan_call` in
 * its `policy.rs`): the `payload`, or, without one, the arguments the model
 * wrote beside `function`.
 */
export function wrappedArguments(args: Record<string, unknown>): unknown {
  if ('payload' in args) {
    return payloadObject(args.payload) ?? args.payload ?? {}
  }
  const {
    function: _function,
    description: _description,
    namespace: _namespace,
    ...beside
  } = args
  return beside
}

/**
 * The functions that replaced the engine's and the workers' event types
 * whose names the naming rule does not give (workers contract §1.1 and §3).
 */
const RENAMED_SOURCES: Readonly<Record<string, string>> = {
  cron: 'cron::on-tick',
  http: 'http::on-request',
  'durable:subscriber': 'queue::on-message',
  'database::row-changed': 'database::on-row-changed',
  state: 'state::on-changed',
  subscribe: 'publish',
  'compose-operation': 'compose::on-operation-progress',
  'console:script': 'ade::ui::asset',
  'console:style': 'ade::ui::asset',
  'console:module': 'ade::ui::asset',
  'console:assets': 'ade::ui::on-assets-changed',
  timer: 'harness::on-timer',
  'harness::triggers-changed': 'harness::on-observers-changed',
  'harness::hook::pre-trigger': 'harness::hook::on-pre-call',
  'harness::hook::post-trigger': 'harness::hook::on-post-call',
  log: 'observability::on-log',
  trace: 'observability::on-span',
  configuration: 'configuration::on-updated',
  'engine::functions-available': 'engine::on-functions-changed',
  'engine::workers-available': 'engine::on-workers-changed',
  stream: 'stream::on-changed',
  'stream:join': 'stream::on-join',
  'stream:leave': 'stream::on-leave',
}

/**
 * The functions whose observers pass args (workers contract §1.3), besides
 * the agent feeds; every other function's observers pass filters.
 */
const ARG_FUNCTIONS: ReadonlySet<string> = new Set([
  'cron::on-tick',
  'http::on-request',
  'queue::on-message',
  'database::on-row-changed',
  'harness::hook::on-pre-turn',
  'harness::hook::on-pre-generate',
  'harness::hook::on-post-generate',
  'harness::hook::on-pre-call',
  'harness::hook::on-post-call',
  'harness::hook::on-post-turn',
  'harness::on-timer',
  'ade::ui::asset',
  'shell::on-changed',
  'shell::on-git-changed',
  'shell::on-job-finished',
  'github::pr::on-event',
  'storage::on-object-created',
  'storage::on-object-deleted',
  'kanban::on-change',
  'kanban::on-comment',
  'stories::on-changed',
  'computer::on-frame-changed',
  'browser::on-frame-event',
  'browser::on-crawl-item',
  'ios-simulator::on-frame-event',
  'demo::on-counter-changed',
])

/** Whether a function's observers pass args: §1.3's list and the agent feeds. */
export function takesArgs(functionId: string): boolean {
  return (
    ARG_FUNCTIONS.has(functionId) ||
    functionId.endsWith('::on-agent-event') ||
    functionId.endsWith('::on-raw-event')
  )
}

/**
 * The function a stored event type names: the fixed table, then the naming
 * rule (`W::X` → `W::on-X`, `a:b` → `a::on-b`; a last segment already
 * starting with `on-` stays).
 */
export function functionOfStoredType(type: string): string {
  const renamed = RENAMED_SOURCES[type]
  if (renamed) return renamed
  if (type.includes('::')) {
    const at = type.lastIndexOf('::')
    const last = type.slice(at + 2)
    return last.startsWith('on-') ? type : `${type.slice(0, at)}::on-${last}`
  }
  const colon = type.indexOf(':')
  return colon > 0
    ? `${type.slice(0, colon)}::on-${type.slice(colon + 1)}`
    : type
}

/** Config keys that only steered the old registration, never the event. */
const DROPPED_KEYS: ReadonlySet<string> = new Set([
  'metadata',
  'condition_function_id',
])

type Fields = Record<string, unknown>

/** The config without the keys that steered the old registration. */
function argsOf(config: Fields): Fields | undefined {
  const args = Object.fromEntries(
    Object.entries(config).filter(([key]) => !DROPPED_KEYS.has(key)),
  )
  return Object.keys(args).length > 0 ? args : undefined
}

/** One `$eq` filter per present config field, at the path given for it. */
function eqFilters(
  config: Fields,
  paths: Readonly<Record<string, string>>,
): Fields | undefined {
  const filters: Fields = {}
  for (const [field, path] of Object.entries(paths)) {
    const value = config[field]
    if (value !== undefined && value !== null) filters[path] = { $eq: value }
  }
  return Object.keys(filters).length > 0 ? filters : undefined
}

/** A `$eq` filter on `input.<field>` for each scalar config field. */
function fieldFilters(config: Fields): Fields | undefined {
  const paths: Record<string, string> = {}
  for (const [field, value] of Object.entries(config)) {
    if (DROPPED_KEYS.has(field)) continue
    if (value === null || typeof value === 'object') continue
    paths[field] = `input.${field}`
  }
  return eqFilters(config, paths)
}

/** What an observer of a stored event type names: function, args, filters. */
export interface StoredSource {
  function_id: string
  args?: Fields
  filters?: Fields
}

function sourceOf(
  function_id: string,
  args?: Fields,
  filters?: Fields,
): StoredSource {
  return {
    function_id,
    ...(args ? { args } : {}),
    ...(filters ? { filters } : {}),
  }
}

/**
 * A stored event type and its config as the source an observer names: the
 * function that replaced the type, with the config as its args (for a
 * function that takes them) or as filters on its input, as the harness
 * translates stored bindings (harness/src/bindings/migrate.rs).
 */
export function sourceOfStored(type: string, config: unknown): StoredSource {
  const fields = recordOf(config) ?? {}
  const functionId = functionOfStoredType(type)
  switch (type) {
    case 'timer':
      return sourceOf(
        functionId,
        typeof fields.at === 'number' ? { at: fields.at } : undefined,
      )
    case 'cron':
      return sourceOf(
        functionId,
        typeof fields.expression === 'string'
          ? { expression: fields.expression }
          : undefined,
      )
    case 'console:script':
    case 'console:style':
    case 'console:module':
      return sourceOf(functionId, {
        kind: type.slice('console:'.length),
        ...argsOf(fields),
      })
    case 'state':
      return sourceOf(
        functionId,
        undefined,
        eqFilters(fields, { scope: 'input.scope', key: 'input.key' }),
      )
    case 'subscribe':
      return sourceOf(
        functionId,
        undefined,
        eqFilters(fields, { topic: 'input.topic' }),
      )
    case 'stream':
    case 'stream:join':
    case 'stream:leave':
      return sourceOf(
        functionId,
        undefined,
        eqFilters(fields, {
          stream_name: 'input.stream_name',
          group_id: 'input.group_id',
        }),
      )
    case 'compose-operation': {
      const filters: Fields = {
        ...eqFilters(fields, { operation_id: 'input.operation_id' }),
        ...(fields.terminal_only === true
          ? { 'input.terminal': { $eq: true } }
          : {}),
      }
      return sourceOf(
        functionId,
        undefined,
        Object.keys(filters).length > 0 ? filters : undefined,
      )
    }
    case 'log':
      return sourceOf(
        functionId,
        undefined,
        fields.level === 'error'
          ? { 'input.severity_number': { $gte: 17 } }
          : undefined,
      )
    case 'configuration':
      return sourceOf(
        functionId,
        undefined,
        eqFilters(fields, { configuration_id: 'input.id' }),
      )
    case 'trace':
    case 'engine::functions-available':
    case 'engine::workers-available':
      return sourceOf(functionId)
    default:
      return takesArgs(functionId)
        ? sourceOf(functionId, argsOf(fields))
        : sourceOf(functionId, undefined, fieldFilters(fields))
  }
}

/**
 * An observer activity record, read from either custom type. A record written
 * before 0.26 has its source translated so the timeline and the panel show
 * the function that replaced its event type.
 */
export function observerFiredOf(data: unknown): ObserverFiredData {
  const record = recordOf(data) ?? {}
  if (typeof record.observer_id === 'string') {
    return record as unknown as ObserverFiredData
  }
  const storedType = stringOf(record.trigger_type)
  const isState = storedType === undefined && typeof record.key === 'string'
  const type = storedType ?? (isState ? 'state' : undefined)
  const source = type
    ? sourceOfStored(
        type,
        record.config !== undefined
          ? record.config
          : isState
            ? { scope: record.scope, key: record.key }
            : undefined,
      )
    : {}
  const {
    subscription_id,
    trigger_id: _triggerId,
    trigger_type: _triggerType,
    config: _config,
    ...rest
  } = record
  return {
    ...(rest as unknown as Omit<ObserverFiredData, 'observer_id'>),
    observer_id: typeof subscription_id === 'string' ? subscription_id : '',
    ...source,
  }
}

/** A text the approval gate cut: 256 characters and `…` (its `redact.rs`). */
const isCut = (text: string) => text.endsWith('…') && [...text].length === 257

/**
 * The gate's excerpt with the values it cut or masked put back from `written`.
 * It is `written` itself when nothing else differs.
 */
function restored(excerpt: unknown, written: unknown): unknown {
  if (excerpt === '<redacted>') return written === undefined ? excerpt : written
  if (typeof written === 'string') {
    if (typeof excerpt === 'string') {
      return isCut(excerpt) && written.startsWith(excerpt.slice(0, -1))
        ? written
        : excerpt
    }
    // The harness reads a value written as JSON text (`parse_embedded` in its
    // `reconcile.rs`).
    try {
      return restored(excerpt, JSON.parse(written))
    } catch {
      return excerpt
    }
  }
  if (Array.isArray(excerpt) && Array.isArray(written)) {
    const items = excerpt.map((value, i) => restored(value, written[i]))
    return items.length === written.length &&
      items.every((value, i) => value === written[i])
      ? written
      : items
  }
  const [cut, whole] = [recordOf(excerpt), recordOf(written)]
  if (!cut || !whole) return excerpt
  const has = (key: string) => Object.hasOwn(whole, key)
  // An argument the harness renamed is the one written name it doesn't send. A
  // masked value doesn't show that it is that one.
  const unsent = Object.keys(whole).filter((key) => !Object.hasOwn(cut, key))
  const renamed = unsent.length === 1 ? whole[unsent[0]] : undefined
  const entries = Object.entries(cut).map(([key, value]) => {
    const from = value === '<redacted>' ? undefined : renamed
    return [key, restored(value, has(key) ? whole[key] : from)] as const
  })
  return unsent.length === 0 &&
    entries.every(([key, value]) => has(key) && value === whole[key])
    ? written
    : Object.fromEntries(entries)
}

/** Every text in `value`, those in JSON text too. */
function textsIn(value: unknown): string[] {
  if (typeof value === 'string') {
    try {
      return [value, ...textsIn(JSON.parse(value))]
    } catch {
      return [value]
    }
  }
  return value !== null && typeof value === 'object'
    ? Object.values(value).flatMap(textsIn)
    : []
}

/**
 * The gate's excerpt with each text it cut put back where only one in `texts`
 * starts like it. For arguments of which it is not known what was sent.
 */
function completed(excerpt: unknown, texts: string[]): unknown {
  if (typeof excerpt === 'string') {
    if (!isCut(excerpt)) return excerpt
    const start = excerpt.slice(0, -1)
    const [whole, ...others] = new Set(texts.filter((t) => t.startsWith(start)))
    return whole === undefined || others.length > 0 ? excerpt : whole
  }
  if (Array.isArray(excerpt)) return excerpt.map((v) => completed(v, texts))
  const fields = recordOf(excerpt)
  if (!fields) return excerpt
  return Object.fromEntries(
    Object.entries(fields).map(([key, v]) => [key, completed(v, texts)]),
  )
}

/**
 * What the approval gate's record says over the row of a waiting call: which
 * function runs, and with what. The harness may send other arguments than the
 * model wrote; the request is then the gate's, with the long values it cuts
 * taken from the written one. Where they agree the written request stays.
 */
export function heldCall(
  held: { functionId: string; input: unknown },
  row: Pick<FunctionCallMessage, 'input' | 'ambiguousArguments'> | undefined,
): Pick<
  FunctionCallMessage,
  'functionId' | 'unresolvedTarget' | 'inputExcerpt'
> & { input?: unknown } {
  // A call still being written has only a start of what is sent.
  const known = recordOf(row?.input)?._streaming === undefined ? row : undefined
  const written = known?.input
  const [sent, asked] = [recordOf(held.input), recordOf(written)]
  // The harness stamps the folder scope on file calls (`filesystem_scope.rs`),
  // in place of one the model wrote.
  const stamped =
    sent && 'fs_scope' in sent && asked && !asked.fs_scope
      ? { ...asked, fs_scope: sent.fs_scope }
      : written
  const input =
    known?.ambiguousArguments === undefined
      ? restored(held.input, stamped)
      : completed(held.input, textsIn(known.ambiguousArguments))
  return {
    functionId: held.functionId,
    unresolvedTarget: false,
    ...(written !== undefined && input === stamped
      ? {}
      : { input, inputExcerpt: true }),
  }
}
